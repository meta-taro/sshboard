<script lang="ts">
	import { invoke } from '@tauri-apps/api/core';
	import { listen } from '@tauri-apps/api/event';
	import { open as openDialog } from '@tauri-apps/plugin-dialog';
	import { onMount } from 'svelte';

	import Icon from '$lib/components/Icon.svelte';
	import { i18n } from '$lib/i18n/i18n.svelte';
	import BundleDialog from '$lib/components/BundleDialog.svelte';
	import FailureNote from '$lib/components/FailureNote.svelte';
	import FenceLinks from '$lib/components/FenceLinks.svelte';
	import type { MessageKey } from '$lib/i18n/messages';
	import { shownFailure, type ShownFailure } from '$lib/screen-failure';
	import Toast from '$lib/components/Toast.svelte';

	import {
		clampListWidth,
		DEFAULT_LIST_WIDTH,
		loadListWidth,
		MIN_LIST_WIDTH,
		saveListWidth
	} from '$lib/splitter.svelte';

	import {
		CONNECTION_COLORS,
		CONNECTION_TAG_MAX_CHARS,
		emptyConnection,
		keyNotice,
		whyNotSavable,
		type Connection,
		type KeyReport
	} from '$lib/connections';
	import { dropTarget, gapForPointer, moveTarget } from '$lib/connection-order';
	import { externalConflict, type Conflict } from '$lib/connections-conflict';

	let items = $state<Connection[]>([]);
	let draft = $state<Connection>(emptyConnection());
	let selectedId = $state<string | null>(null);
	let storePath = $state('');
	let notice = $state<string | null>(null);
	let failure = $state<ShownFailure | null>(null);

	/** 断られた理由を、表示の言語の文と詳細にする（実行体は文ではなく符丁で返します）。 */
	function describe(error: unknown): ShownFailure {
		return shownFailure(error, (key, vars) => i18n.t(key, vars));
	}

	/** 「何をしようとして」を頭に添える。**詳細は落とさない。** */
	function describeAs(key: MessageKey, error: unknown): ShownFailure {
		const shown = describe(error);
		return { text: i18n.t(key, { detail: shown.text }), detail: shown.detail };
	}

	// **編集を始めたときの姿。**外から書き換わったかを見るのに要る（D59）。
	// 保存を押した瞬間に、相手の変更が下書きで消えるのを黙って通さないため。
	let baseline = $state<Connection | null>(null);
	let conflict = $state<Conflict>(null);

	let listWidth = $state(DEFAULT_LIST_WIDTH);
	let manager: HTMLElement | undefined = $state();
	let dragging = $state(false);
	/** **いきなり消さない**（product-baseline §13）。押してから、もう一度確かめる。 */
	// ---- 並べ替え（dbboard から移植）----
	//
	// **HTML5 の drag-and-drop は使いません。**Tauri は OS の drag-drop を
	// webview より先に窓が取るので、`dragDropEnabled: false` にしない限り
	// 画面へ届きません。**それは後で「窓へ .sshbx を落とす」に要る切り替え**なので、
	// ここを楽にするために使い切らない。pointer events で書きます。
	//
	// 位置ではなく識別子を Rust へ渡します（`connection_move`）。
	let rowDragFrom = $state<number | null>(null);
	let rowDragGap = $state<number | null>(null);
	let listEl: HTMLElement | undefined = $state();
	let moving = $state(false);

	// **掴んでいる間、行は動きません。**動く線は挿入位置の線だけ。
	// 行が動くと、ここで読む中点も動いて、境目で行き先が震えます。
	function rowMidpoints(): number[] {
		if (!listEl) return [];
		return [...listEl.querySelectorAll('li.row-line')].map((element) => {
			const box = element.getBoundingClientRect();
			return box.top + box.height / 2;
		});
	}

	function beginRowDrag(event: PointerEvent, index: number) {
		if (moving) return;
		// **掴んだ指が取っ手から外れても続くように。**取っ手は数ピクセルしかありません。
		(event.currentTarget as HTMLElement).setPointerCapture(event.pointerId);
		event.preventDefault();
		rowDragFrom = index;
		rowDragGap = index;
	}

	function trackRowDrag(event: PointerEvent) {
		if (rowDragFrom === null) return;
		rowDragGap = gapForPointer(event.clientY, rowMidpoints());
	}

	async function finishRowDrag() {
		const from = rowDragFrom;
		const gap = rowDragGap;
		rowDragFrom = null;
		rowDragGap = null;
		if (from === null || gap === null) return;
		const target = dropTarget(from, gap, items.length);
		if (target === null) return;
		await moveTo(items[from].id, target);
	}

	function cancelRowDrag() {
		rowDragFrom = null;
		rowDragGap = null;
	}

	// **取っ手はキーボードの口でもあります。**取っ手へ tab して ↑ ↓。
	// つかめない人にも同じことができないと、並べ替えは無いのと同じです。
	function onGripKey(event: KeyboardEvent, index: number) {
		if (event.key !== 'ArrowUp' && event.key !== 'ArrowDown') return;
		event.preventDefault();
		const target = moveTarget(index, event.key === 'ArrowUp' ? -1 : 1, items.length);
		if (target === null) return;
		void moveTo(items[index].id, target);
	}

	async function moveTo(id: string, to: number) {
		moving = true;
		failure = null;
		try {
			await invoke('connection_move', { id, to });
			await reload();
			notice = i18n.t('conn.moved');
		} catch (error: unknown) {
			// **握り潰さない。**並べ替えたつもりで並んでいない、が一番困ります。
			failure = describe(error);
		} finally {
			moving = false;
		}
	}

	let confirmingDelete = $state(false);

	/* --- 書き出し／取り込み（D18） --- */

	/** 書き出しに選んだ接続。**既定は空** — 押した覚えのないものを渡さない。 */
	let ticked = $state<string[]>([]);
	/**
	 * 開いているダイアログ。**中身はすべて `BundleDialog` が持ちます。**
	 *
	 * 幅 250px の柱に説明文・ファイル選び・パスフレーズ・ボタン 2 つを詰め込んでおり、
	 * **文字が折り返して読めない**と実機で言われました（Windows・2026-09-03）。
	 * dbboard もこの種の機能はダイアログにしています（`BackupDialog`）。
	 */
	let transfer = $state<'export' | 'import' | null>(null);

	function toggleTicked(id: string) {
		ticked = ticked.includes(id) ? ticked.filter((held) => held !== id) : [...ticked, id];
	}

	function containerWidth(): number {
		return manager?.getBoundingClientRect().width ?? 0;
	}

	function applyWidth(next: number) {
		listWidth = clampListWidth(next, containerWidth());
		saveListWidth(listWidth);
	}

	function startDrag(event: PointerEvent) {
		dragging = true;
		(event.currentTarget as HTMLElement).setPointerCapture(event.pointerId);
	}

	function onDrag(event: PointerEvent) {
		if (!dragging || !manager) return;
		applyWidth(event.clientX - manager.getBoundingClientRect().left);
	}

	function endDrag(event: PointerEvent) {
		dragging = false;
		(event.currentTarget as HTMLElement).releasePointerCapture(event.pointerId);
	}

	/** **ダブルクリックで定位置へ戻す。** */
	function resetWidth() {
		applyWidth(DEFAULT_LIST_WIDTH);
	}

	/** 掴めない人のために、矢印キーでも動かせるようにする。 */
	function onSplitterKey(event: KeyboardEvent) {
		const step = event.shiftKey ? 40 : 10;
		if (event.key === 'ArrowLeft') applyWidth(listWidth - step);
		else if (event.key === 'ArrowRight') applyWidth(listWidth + step);
		else if (event.key === 'Home' || event.key === 'Enter') resetWidth();
		else return;
		event.preventDefault();
	}

	/** 編集中なら、自分自身の識別子は重複扱いにしない。 */
	const takenIds = $derived(items.map((item) => item.id).filter((id) => id !== selectedId));
	const blocker = $derived(whyNotSavable(draft, takenIds));

	/**
	 * 一度でも離れた欄。**打ち始める前から赤くしない**ため（#32）。
	 *
	 * 新規の登録は全部空から始まります。**空を即座に赤くすると、
	 * 何も間違えていないのに画面が赤だらけ**になり、本当の間違いが埋もれます。
	 */
	let touched = $state(new Set<string>());

	/** いま赤くする欄。**止めている欄で、かつ一度は触った所。** */
	const invalidField = $derived(
		blocker && touched.has(blocker.field) ? blocker.field : null
	);

	function leave(field: string) {
		touched = new Set([...touched, field]);
	}
	const blockerText = $derived(
		blocker ? i18n.t(blocker.key, { ...blocker }) : ''
	);
	/**
	 * 指した鍵が何なのか。**判定は Rust が中身を見て返します**（D28）。
	 *
	 * ここで拡張子を見ないこと。`*.tera.ppk` の中身が OpenSSH 秘密鍵だった、が
	 * 実際に在り、**要らない変換作業へ人を送っていました。**
	 */
	let keyReport = $state<KeyReport | null>(null);
	const keyLine = $derived(keyNotice(draft.key_path, keyReport));

	/** 鍵のパスが変わるたびに見に行く。**人が「判定」を押す必要は無い。** */
	$effect(() => {
		const path = draft.key_path?.trim() ?? '';
		if (!path) {
			keyReport = null;
			return;
		}
		let alive = true;
		invoke<KeyReport>('inspect_key_file', { path })
			.then((report) => {
				// 打っている途中の古い結果で上書きしない。
				if (alive) keyReport = report;
			})
			.catch(() => {
				// 見に行けないだけ。**登録は妨げない**（繋ぐときに正直に失敗する）。
				if (alive) keyReport = null;
			});
		return () => {
			alive = false;
		};
	});

	/** 鍵をファイル選択で選ぶ。**パスを手で打たせない。** */
	/* --- 認証のやり方（Issue #7） --- */

	type AuthMode = 'agent' | 'key' | 'password';

	/**
	 * いま選ばれている認証のやり方。
	 *
	 * **保存されるのは「鍵のパス」と「パスワードの参照名」だけ**で、
	 * どちらを使うかという項目は持ちません（内部の分岐は
	 * 鍵 → パスワード → agent の順）。ここはその分岐を**画面に映しているだけ**です。
	 */
	let authMode = $state<AuthMode>('agent');

	/** いまの中身から、選ばれているはずのやり方を決める。 */
	function authModeOf(entry: Connection, storedPassword: boolean): AuthMode {
		if (entry.key_path && entry.key_path.trim() !== '') return 'key';
		if (storedPassword) return 'password';
		return 'agent';
	}

	/**
	 * やり方を選び直す。**使わなくなる方は、その場で片付けます**（Issue #7）。
	 *
	 * 使う予定のない秘密が OS の資格情報ストアに残り続けるのは、
	 * **こちらが開けた口の落とし前**です。選び直した時点で消します。
	 */
	async function chooseAuth(mode: AuthMode) {
		authMode = mode;
		if (mode !== 'key') {
			draft = { ...draft, key_path: null };
		}
		if (mode !== 'password') {
			passwordDraft = '';
			// **預けたままにしない。**使われないと分かった時点で消します。
			if (hasPassword && selectedId) {
				try {
					await invoke('connection_password_save', { id: selectedId, password: '' });
					hasPassword = false;
				} catch (error: unknown) {
					failure = describe(error);
				}
			}
		}
	}

	/* --- ログインのパスワード（鍵を使わないとき） --- */

	/**
	 * 入力中のパスワード。**保存したら捨てます。**
	 *
	 * 置き場所は OS の資格情報ストアで、接続に入るのは参照名だけです（D11）。
	 * **画面がパスワードを持ち続けません。**
	 */
	let passwordDraft = $state('');
	/** 既に預けてあるか。**中身は取り出しません**（あるか無いかだけ）。 */
	let hasPassword = $state(false);

	/**
	 * **パスフレーズを預けてあるか**（実運用の要望・2026-09-28）。
	 *
	 * **接続ごとに持ちます。**全体で 1 つの印にしません —— 実機は接続を 2 本持っていて、
	 * **片方だけ預ける**ことが起こります。
	 */
	let hasPassphrase = $state(false);

	async function loadHasPassphrase(id: string) {
		hasPassphrase = false;
		if (!id) return;
		try {
			hasPassphrase = await invoke<boolean>('connection_has_passphrase', { id });
		} catch {
			/* 分からなければ「無い」として扱う。**あると偽らない。** */
		}
	}

	/**
	 * **預けたパスフレーズを消す。**
	 *
	 * **「預ける」より、こちらのほうが大事**です ——
	 * 預けっぱなしで消せないのが、いちばん悪い形になります。
	 */
	async function forgetPassphrase() {
		if (!selectedId) return;
		try {
			await invoke('connection_passphrase_save', { id: selectedId, passphrase: '' });
			await loadHasPassphrase(selectedId);
		} catch (error: unknown) {
			failure = describe(error);
		}
	}

	async function loadHasPassword(id: string) {
		hasPassword = false;
		if (!id) return;
		try {
			hasPassword = await invoke<boolean>('connection_has_password', { id });
		} catch {
			/* 分からなければ「無い」として扱う。**あると偽らない。** */
		}
	}

	async function savePassword() {
		if (!selectedId) return;
		try {
			await invoke('connection_password_save', { id: selectedId, password: passwordDraft });
			// **入力欄から消す。**画面に残す理由がありません。
			passwordDraft = '';
			await loadHasPassword(selectedId);
		} catch (error: unknown) {
			failure = describe(error);
		}
	}

	async function pickKey() {
		try {
			const picked = await openDialog({ multiple: false, directory: false });
			if (typeof picked === 'string') draft = { ...draft, key_path: picked };
		} catch (error: unknown) {
			failure = describe(error);
		}
	}

	async function reload() {
		try {
			items = await invoke<Connection[]>('connections_list');
			conflict = externalConflict(baseline, items);
		} catch (error: unknown) {
			failure = describeAs('err.list', error);
		}
	}

	function startNew() {
		draft = emptyConnection();
		selectedId = null;
		baseline = null;
		conflict = null;
		notice = null;
		confirmingDelete = false;
		passwordDraft = '';
		hasPassword = false;
		// **前の接続の「預けてある」を持ち越さない。**
		hasPassphrase = false;
		authMode = 'agent';
	}

	function edit(item: Connection) {
		draft = { ...item };
		baseline = { ...item };
		conflict = null;
		selectedId = item.id;
		notice = null;
		confirmingDelete = false;
		// **前の接続のパスワードを持ち越さない。**
		passwordDraft = '';
		void loadHasPassphrase(item.id);
		void loadHasPassword(item.id).then(() => {
			authMode = authModeOf(item, hasPassword);
		});
	}

	/**
	 * **`~/.ssh/config` から読んだ候補**（UI 案・4 枚目）。
	 *
	 * **読むのは人の操作に限ります。**AI にこの口はありません ——
	 * あのファイルは**接続先そのものの一覧**で、
	 * 人が繋いでいない所まで全部並んでいます（禁止事項 4 / D11）。
	 *
	 * **1 バイトも書きません。**ssh 本体と他の道具が共有しているファイルなので、
	 * **こちらの書式の思い込みで壊すと、人は ssh そのものを失います。**
	 *
	 * **そのままでは登録しません。**人が 1 件ずつ押して足します。
	 */
	type Candidate = {
		id: string;
		host: string;
		port: number | null;
		user: string | null;
		keyPath: string | null;
	};
	let candidates = $state<Candidate[] | null>(null);

	async function readSshConfig() {
		failure = null;
		try {
			candidates = await invoke<Candidate[]>('ssh_config_candidates');
		} catch (error: unknown) {
			// **握り潰さない。**読めなかったのと 0 件は別です。
			failure = describe(error);
			candidates = null;
		}
	}

	/**
	 * **もう登録されている名前か。**
	 *
	 * `connection_save` は同じ識別子を**上書き**します。`~/.ssh/config` に
	 * 同じ名前が在ると、押した瞬間に**人が並べた柵（`write_roots`）ごと消えます** ——
	 * 「取り込んだら AI が書けなくなった」を作らないため、押せる所に出しません。
	 *
	 * **出して断るのでは駄目です。**人は押してから理由を探すことになります。
	 */
	function alreadyHere(id: string): boolean {
		return items.some((held) => held.id === id);
	}

	/** 候補を 1 件登録する。**既定を当てるのはここ**（Rust 側は埋めません）。 */
	async function addCandidate(one: Candidate) {
		failure = null;
		try {
			await invoke('connection_save', {
				entry: {
					id: one.id,
					name: one.id,
					host: one.host,
					// **書いていなければ 22。**Rust 側で埋めると
					// 「書いてあった 22」と区別できないので、ここで当てます。
					port: one.port ?? 22,
					user: one.user ?? '',
					key_path: one.keyPath,
					// **柵は空のまま**（D22 —— 既定は空＝AI は読むだけ）。
					write_roots: []
				}
			});
			candidates = (candidates ?? []).filter((held) => held.id !== one.id);
			await reload();
		} catch (error: unknown) {
			failure = describe(error);
		}
	}

	async function save() {
		failure = null;
		try {
			await invoke('connection_save', { entry: draft });
			notice = i18n.t('conn.saved', { id: draft.id });
			selectedId = draft.id;
			// **基準は、書いた下書きではなく読み直したものにする。**
			// Rust 側が整えた分（既定の port、空文字を null へ）を下書きと比べると、
			// **保存した直後に「外から変わった」と出ます。**
			baseline = null;
			conflict = null;
			await reload();
			baseline = items.find((item) => item.id === draft.id) ?? null;
		} catch (error: unknown) {
			failure = describeAs('err.save', error);
		}
	}

	async function remove(id: string) {
		failure = null;
		confirmingDelete = false;
		try {
			await invoke('connection_delete', { id });
			notice = i18n.t('conn.removed', { id });
			if (selectedId === id) startNew();
			await reload();
		} catch (error: unknown) {
			failure = describeAs('err.delete', error);
		}
	}

	onMount(() => {
		const stops: Array<() => void> = [];

		listWidth = clampListWidth(loadListWidth(), containerWidth());

		reload();
		invoke<string>('connections_path')
			.then((path) => (storePath = path))
			.catch(() => {
				/* 置き場所が分からなくても一覧は出す */
			});

		// **人と AI の両方が一覧を書き換える。**
		// 開いたときに 1 回読むだけだと、AI が足した接続を人が知らないままになる
		// （PRD §4-2「AI の操作が人の画面にその場で流れる」）。
		listen('connections://changed', () => {
			reload();
		})
			.then((stop) => stops.push(stop))
			.catch((error: unknown) => {
				failure = describeAs('err.subscribe.list', error);
			});

		return () => stops.forEach((stop) => stop());
	});
</script>

<section
	class="manager"
	class:dragging
	style:--list-width="{listWidth}px"
	bind:this={manager}
	aria-label={i18n.t('conn.manager')}
>
	<aside class="list shell">
		<div class="core list-core">
		<div class="list-head">
			<span>{i18n.t('conn.heading')}</span>
			<button type="button" class="new" onclick={startNew}>
				<Icon name="plus" size={13} />
				{i18n.t('conn.new')}
			</button>
		</div>

		<!--
			**`~/.ssh/config` から読む**（UI 案・4 枚目）。
			**読むのは人の操作に限ります** —— AI にこの口はありません。
			**書きません。**そのままでは登録せず、人が 1 件ずつ押して足します。
		-->
		<div class="import-bar">
			<button type="button" class="ghost tiny" onclick={() => void readSshConfig()}>
				<Icon name="file" size={11} />
				{i18n.t('conn.import')}
			</button>
		</div>
		{#if candidates !== null}
			{#if candidates.length === 0}
				<p class="import-none">{i18n.t('conn.import.none')}</p>
			{:else}
				<p class="import-found">
					{i18n.t('conn.import.found', { count: String(candidates.length) })}
				</p>
				<ul class="import-list">
					{#each candidates as one (one.id)}
						<li>
							<span class="import-id" data-secret>{one.id}</span>
							<!-- **接続先は伏せられる所**（禁止事項 4）。 -->
							<span class="import-where" data-secret>
								{one.user ? `${one.user}@` : ''}{one.host}{one.port ? `:${one.port}` : ''}
							</span>
							{#if alreadyHere(one.id)}
								<!--
									**もう在る名前は押せません。**押すと上書きで、
									人が並べた柵ごと消えます。**黙って隠さず、そう言います。**
								-->
								<span class="import-here">{i18n.t('conn.import.here')}</span>
							{:else}
								<button type="button" class="ghost tiny" onclick={() => void addCandidate(one)}>
									{i18n.t('conn.import.add')}
								</button>
							{/if}
						</li>
					{/each}
				</ul>
			{/if}
		{/if}

		<div class="transfer-bar">
			<button
				type="button"
				class="ghost tiny"
				onclick={() => (transfer = 'export')}
				disabled={ticked.length === 0}
				title={ticked.length === 0 ? i18n.t('bundle.export.none') : ''}
			>
				<Icon name="download" size={11} />
				{i18n.t('bundle.export', { count: String(ticked.length) })}
			</button>
			<button type="button" class="ghost tiny" onclick={() => (transfer = 'import')}>
				<Icon name="upload" size={11} />
				{i18n.t('bundle.import')}
			</button>
		</div>

		{#if items.length === 0}
			<p class="empty">{i18n.t('conn.empty')}</p>
		{:else}
			<ul bind:this={listEl}>
				{#each items as item, index (item.id)}
					<li
						class="row-line"
						class:row-dragging={rowDragFrom === index}
						class:drop-before={rowDragGap === index && rowDragFrom !== null}
						class:drop-after={rowDragGap === items.length &&
							index === items.length - 1 &&
							rowDragFrom !== null}
					>
						<!--
							**並べ替えの取っ手**（D5: dbboard に実装があるので引き上げる）。
							行そのものは「開く」のままです — 掴む所を分けないと、
							**開こうとして並びが変わる**という一番いやな取り違えが起きます。
						-->
						<button
							type="button"
							class="grip"
							disabled={moving}
							title={i18n.t('conn.grip')}
							aria-label={i18n.t('conn.grip')}
							onpointerdown={(event) => beginRowDrag(event, index)}
							onpointermove={trackRowDrag}
							onpointerup={finishRowDrag}
							onpointercancel={cancelRowDrag}
							onkeydown={(event) => onGripKey(event, index)}
						>
							⠿
						</button>
						<!--
							**書き出しに選ぶ印。**行そのものは「開く」ままにします
							（既存の操作を変えない）。チェックは別の当たり判定にして、
							**押し間違いで接続先が 1 つ余計に渡ることを防ぎます。**
						-->
						<!-- **押せる範囲は見た目より広く**（label が受け持つ）。枠は印そのものに描く。 -->
						<label class="tick-hit">
							<input
								type="checkbox"
								class="tick"
								checked={ticked.includes(item.id)}
								onchange={() => toggleTicked(item.id)}
								aria-label={i18n.t('bundle.tick', { name: item.name || item.id })}
							/>
						</label>
						<button
							type="button"
							class="row"
							class:selected={item.id === selectedId}
							style:--row-mark={item.color ? `var(--mark-${item.color})` : 'var(--accent)'}
							onclick={() => edit(item)}
						>
							<span class="row-top">
								<span
									class="chip"
									style:background={item.color ? `var(--mark-${item.color})` : 'transparent'}
									style:border-color={item.color ? `var(--mark-${item.color})` : 'var(--hairline-strong)'}
									aria-hidden="true"
								></span>
								<span class="row-name" data-secret>{item.name || item.id}</span>
								{#if item.tag}
									<span
										class="row-tag"
										style:color={item.color
											? `color-mix(in srgb, var(--mark-${item.color}) 55%, var(--fg))`
											: 'var(--fg-muted)'}
										data-secret
									>
										{item.tag}
									</span>
								{/if}
							</span>
							<span class="row-id" data-secret>{item.id}</span>
							<!--
								**柵を、接続の一覧にも**（UI 案・2026-10-21／D22）。

								柵は接続ごとに人が決めるものなのに、**接続を選ぶ画面に
								出ていませんでした** —— どの接続で AI が書けるのかを、
								一覧では比べられなかった。

								**既定は空＝AI は読むだけ。**それが普通の状態なので
								**警告には見せません。**色が付くのは柵が在るときだけ。
							-->
							<span class="row-fence" class:open={(item.write_roots?.length ?? 0) > 0}>
								{#if (item.write_roots?.length ?? 0) > 0}
									<Icon name="lock" size={10} />
									{i18n.t('conn.fence.some', {
										count: String(item.write_roots?.length ?? 0)
									})}
									<span class="row-fence-first" data-secret>{item.write_roots?.[0]}</span>
								{:else}
									{i18n.t('conn.fence.none')}
								{/if}
							</span>
						</button>
					</li>
				{/each}
			</ul>
		{/if}

		{#if storePath}
			<p class="path" title={storePath} data-secret>{storePath}</p>
		{/if}
		</div>
	</aside>

	<!--
		WAI-ARIA の「window splitter」は、**焦点を当てられる separator** がそのまま定義です
		（矢印キーで動かせる必要がある）。lint は separator を非対話とみなすので、
		ここだけ黙らせます。**キーボードで動かせる状態を保つこと。**
	-->
	<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
	<!-- svelte-ignore a11y_no_noninteractive_tabindex -->
	<div
		class="splitter"
		role="separator"
		aria-orientation="vertical"
		aria-label={i18n.t('conn.splitter')}
		aria-valuenow={listWidth}
		aria-valuemin={MIN_LIST_WIDTH}
		tabindex="0"
		onpointerdown={startDrag}
		onpointermove={onDrag}
		onpointerup={endDrag}
		onpointercancel={endDrag}
		ondblclick={resetWidth}
		onkeydown={onSplitterKey}
	></div>

	<div class="form shell">
		<div class="core form-core">
		<!-- **失敗はここに残す。**直すべきことは消えてはいけません。
		     済んだことはトーストへ（見切れて気づけない、と実機で言われた）。 -->
		{#if failure}
			<FailureNote {failure} wide />
		{/if}

		<!-- **外から書き換わったことを、保存の前に知らせる。**
		     読み直しは下書きを触らないので、画面が消されることはありません。
		     消えるのは相手の変更の側です（D59）。 -->
		{#if conflict}
			<p class="conflict" role="status">
				{conflict === 'gone' ? i18n.t('conn.goneOutside') : i18n.t('conn.changedOutside')}
			</p>
		{/if}

		<label>
			<span>{i18n.t('conn.id')}</span>
			<input
				bind:value={draft.id}
				placeholder="web-prod"
				disabled={selectedId !== null}
				class:invalid={invalidField === 'id'}
				aria-invalid={invalidField === 'id'}
				onblur={() => leave('id')}
			/>
			<small>{i18n.t('conn.id.help')}</small>
		</label>

		<label>
			<span>{i18n.t('conn.name')}</span>
			<input bind:value={draft.name} placeholder="Web (prod)" />
		</label>

		<div class="pair">
			<label>
				<span><Icon name="server" size={12} />{i18n.t('conn.host')}</span>
				<input
					bind:value={draft.host}
					spellcheck="false"
					class:invalid={invalidField === 'host'}
					aria-invalid={invalidField === 'host'}
					onblur={() => leave('host')}
				/>
			</label>
			<label>
				<span>{i18n.t('conn.port')}</span>
				<input
					type="number"
					bind:value={draft.port}
					min="1"
					max="65535"
					class:invalid={invalidField === 'port'}
					aria-invalid={invalidField === 'port'}
					onblur={() => leave('port')}
				/>
			</label>
		</div>

		<label>
			<span><Icon name="user" size={12} />{i18n.t('conn.user')}</span>
			<input
				bind:value={draft.user}
				spellcheck="false"
				class:invalid={invalidField === 'user'}
				aria-invalid={invalidField === 'user'}
				onblur={() => leave('user')}
			/>
		</label>

		<!--
			**認証のやり方は 1 つだけ選ばせる**（Issue #7）。

			以前は鍵の欄とパスワードの欄が同時に出ており、
			**鍵で繋ぐ人が、使われないパスワードを資格情報ストアへ預けてしまいました。**
			「鍵を使うのか、パスワードを使うのか」は排他なので、UI も排他にします。

			内部の分岐（鍵 → パスワード → agent）も、これで画面から読めるようになります。
		-->
		<fieldset class="auth">
			<legend>{i18n.t('conn.auth')}</legend>
			<div class="auth-choices">
				{#each ['agent', 'key', 'password'] as const as mode (mode)}
					<label class="auth-choice" class:on={authMode === mode}>
						<input
							type="radio"
							name="auth-mode"
							value={mode}
							checked={authMode === mode}
							onchange={() => chooseAuth(mode)}
						/>
						{i18n.t(`conn.auth.${mode}`)}
					</label>
				{/each}
			</div>

			{#if authMode === 'agent'}
				<small>{i18n.t('conn.auth.agent.help')}</small>
			{:else if authMode === 'key'}
				<div class="key-row">
					<input
						bind:value={draft.key_path}
						placeholder={i18n.t('conn.key.placeholder')}
						spellcheck="false"
					/>
					<button type="button" onclick={pickKey}>{i18n.t('conn.key.pick')}</button>
				</div>
				<!-- **形式は製品が見分けます**（D28）。人が拡張子を気にする必要はありません。 -->
				{#if keyLine.tone !== 'none'}
					<small class="key-note" class:bad={keyLine.tone === 'error'}>
						<Icon name={keyLine.tone === 'error' ? 'warning' : 'check'} size={11} />
						{i18n.t(keyLine.key, { format: keyLine.format })}
					</small>
				{:else}
					<small>{i18n.t('conn.auth.key.help')}</small>
				{/if}
				<!--
					**預けてあることが、ここで分かります**（実運用の要望・2026-09-28）。
					**預けたこと自体を忘れるのが、いちばん困る形**なので、
					**消す口と同じ行**に置きます。
				-->
				{#if hasPassphrase}
					<small class="key-note">
						<Icon name="check" size={11} />
						{i18n.t('conn.passphrase.have')}
						<button type="button" class="forget" onclick={forgetPassphrase}>
							{i18n.t('conn.passphrase.forget')}
						</button>
					</small>
				{/if}
			{:else if selectedId === null}
				<small>{i18n.t('conn.password.saveFirst')}</small>
			{:else}
				<div class="row">
					<input
						type="password"
						bind:value={passwordDraft}
						placeholder={hasPassword
							? i18n.t('conn.password.stored')
							: i18n.t('conn.password.placeholder')}
						autocomplete="off"
					/>
					<button type="button" onclick={savePassword} disabled={passwordDraft.length === 0}>
						{i18n.t('conn.password.keep')}
					</button>
				</div>
				<small>{hasPassword ? i18n.t('conn.password.have') : i18n.t('conn.password.help')}</small>
			{/if}
		</fieldset>

		<div class="mark-row">
			<label class="tag">
				<span><Icon name="tag" size={12} />{i18n.t('conn.tag', { max: CONNECTION_TAG_MAX_CHARS })}</span>
				<input
					bind:value={draft.tag}
					maxlength={CONNECTION_TAG_MAX_CHARS}
					placeholder="prod / dev2"
				/>
				<small>{i18n.t('conn.tag.help')}</small>
			</label>
			<label>
				<span><Icon name="palette" size={12} />{i18n.t('conn.color')}</span>
				<div class="swatches">
					{#each CONNECTION_COLORS as color (color)}
						<button
							type="button"
							class="swatch"
							class:picked={draft.color === color}
							style:background="var(--mark-{color})"
							title={color}
							aria-label={color}
							onclick={() => (draft.color = color)}
						></button>
					{/each}
				</div>
				<button type="button" class="clear-mark" onclick={() => (draft.color = null)}>
					{i18n.t('conn.color.none')}
				</button>
			</label>
		</div>

		<!-- **囲いを人が決める**（D22）。空のままなら AI は 1 バイトも書けない。 -->
		<label>
			<span><Icon name="upload" size={12} />{i18n.t('conn.write')}</span>
			<textarea
				rows="2"
				value={(draft.write_roots ?? []).join('\n')}
				placeholder={i18n.t('conn.write.placeholder')}
				spellcheck="false"
				oninput={(event) => {
					draft.write_roots = (event.currentTarget as HTMLTextAreaElement).value
						.split('\n')
						.map((line) => line.trim())
						.filter((line) => line.length > 0);
				}}
			></textarea>
			<small>{i18n.t('conn.write.help')}</small>
		</label>
		<!-- **保存した**許可で調べる（実行体が持つのは保存した一覧）。空なら探す場所が無い。 -->
		{#if selectedId && (baseline?.write_roots?.length ?? 0) > 0}
			{#key selectedId}
				<FenceLinks connection={selectedId} />
			{/key}
		{/if}

		<div class="actions">
			<button type="button" class="cta" onclick={save} disabled={blocker !== null}>
				<span>{i18n.t('conn.save')}</span>
				<span class="cta-icon"><Icon name="check" size={13} /></span>
			</button>
			{#if selectedId && !confirmingDelete}
				<button type="button" class="danger" onclick={() => (confirmingDelete = true)}>
					<Icon name="trash" size={13} />
					{i18n.t('conn.delete')}
				</button>
			{/if}
			{#if blockerText}
				<!-- **色だけに頼らない。**印と `role="alert"` を添える（#32）。 -->
				<span class="blocker" role="alert">
					<Icon name="warning" size={12} />
					{blockerText}
				</span>
			{/if}
		</div>

		{#if selectedId && confirmingDelete}
			<p class="confirm" role="alert">
				<strong>{i18n.t('conn.delete.confirm', { id: selectedId })}</strong>
				{i18n.t('conn.delete.scope')}
				<span class="confirm-actions">
					<button type="button" class="danger" onclick={() => remove(selectedId ?? '')}>
						{i18n.t('conn.delete.yes')}
					</button>
					<button type="button" onclick={() => (confirmingDelete = false)}>
						{i18n.t('conn.delete.no')}
					</button>
				</span>
			</p>
		{/if}
		</div>
	</div>
</section>

{#if notice}
	<Toast text={notice} onDone={() => (notice = null)} />
{/if}

{#if transfer !== null}
	<BundleDialog
		mode={transfer}
		ids={ticked}
		onClose={() => (transfer = null)}
		onImported={() => {
			ticked = [];
			reload();
		}}
	/>
{/if}

<style>
	/* 面は入れ子（外殻 → 芯）。**背景に直接置かない。**
	   色は tokens.css の変数だけ。**ここに 16 進数を書かない。** */
	.manager {
		display: grid;
		grid-template-columns: var(--list-width) 10px 1fr;
		gap: 0;
		flex: 1;
		min-height: 0;
	}

	.list,
	.form {
		min-height: 0;
		/* 格子の 1fr は中身より細くならない。中身の最も長い札が、面ごと窓の外へ押し出していた。 */
		min-width: 0;
		display: flex;
		flex-direction: column;
	}

	.list-core,
	.form-core {
		display: flex;
		flex-direction: column;
		min-height: 0;
		overflow: hidden;
	}

	.list-core {
		padding: 16px 12px;
		gap: 8px;
		/* **入りきらないときは、列ごと巻き取る。**字を 200% にした 860×600 では上の帯が窓の半分近くを取り、一覧が高さ 0 に潰れて 1 行も見えず押せなかった（2026-12-24）。
		   普段は一覧（ul）が自分の中で巻き取るので、ここは動かない。 */
		overflow-y: auto;
	}

	/* 案: 詳細の芯は 22px 24px・項目の間は 20px。詰めると古く見えます。 */
	.form-core {
		padding: 22px 24px;
		gap: 20px;
		overflow-y: auto;
	}

	@media (max-width: 720px) {
		.manager {
			grid-template-columns: 1fr;
			grid-template-rows: minmax(130px, 32%) 1fr;
			gap: 0.5rem;
		}

		.splitter {
			display: none;
		}
	}



	/* --- 書き出し／取り込み（D18） --- */

	.transfer-bar {
		display: flex;
		gap: 0.4rem;
		padding: 0 0.6rem 0.4rem;
		flex-wrap: wrap;
		/*
		 * **札を 2 行に折らない**（英語の `Export (0)` で折れていました）。
		 * 日本語の「書き出す (0)」では収まるので、**英語でしか出ません。**
		 */
		white-space: nowrap;
	}
	.row-line {
		display: flex;
		align-items: center;
		gap: 0.5rem;
	}

	/*
	 * **当たり判定を分ける。**行は「開く」、印は「渡す」。
	 * 同じ所に重ねると、開いたつもりで渡す物が増えます。
	 *
	 * **既定の大きさ（13px 前後）では小さすぎました**（実機の指摘）。
	 * ここで押し間違えると、**渡すつもりのないサーバーが 1 台混ざります。**
	 * 押せる範囲は見た目より広く取ります。
	 */
	/*
	 * 見た目より広い当たり判定。**枠を広げずに押しやすくする。**
	 * padding で当たり判定を広げ、同じ分の負のマージンで見た目の位置を戻す。
	 * **padding は印ではなく包む label に持たせる** —— 印は自分で枠を描くので（tokens.css）、
	 * 印に padding があると、枠が広げた範囲の外周に描かれてしまう。
	 */
	.tick-hit {
		flex: 0 0 auto;
		display: inline-flex;
		align-items: center;
		padding: 8px;
		margin: -8px -4px -8px 0;
		cursor: pointer;
	}

	/*
	 * **20px。**表示倍率 125% と 150% のどちらでも、画素の数が整数になる大きさ（25 と 30）。
	 * 以前の 18px は 125% で 22.5 画素になり、印の位置の端数しだいで
	 * 「上と左は 2 画素、下と右は 1 画素」に割れました（位置は書体で変わるので、
	 * Linux の標準の書体で出た）。大きさを変えるときは 4px の倍数にすること。
	 */
	.tick {
		width: 20px;
		height: 20px;
	}

	.tick:focus-visible {
		outline: 2px solid var(--accent);
		outline-offset: 2px;
		border-radius: 4px;
	}

	/*
	 * **並べ替えの取っ手。**普段は薄く、行に触れると出ます。
	 *
	 * 常に濃く出すと、**押す物ではなく状態の印**に見えます。
	 * ただし完全に消すと「並べ替えられない」と読まれる — 実際そう言われました。
	 * だから 0 ではなく薄く残します。
	 *
	 * focus でも出すこと。**▲▼ を置かない代わりに、ここがキーボードの口**で、
	 * tab で来られるのに見えない控えは、無い控えより悪い。
	 */
	.grip {
		flex: 0 0 auto;
		border: 0;
		background: none;
		padding: 0 2px;
		color: var(--fg-muted);
		cursor: grab;
		line-height: 1;
		opacity: 0.35;
		/* 掴んだ指で画面が動かないように。**触る機械で要ります。** */
		touch-action: none;
	}

	.row-line:hover .grip:not(:disabled),
	.grip:focus-visible:not(:disabled) {
		opacity: 1;
	}

	.grip:focus-visible {
		outline: 2px solid var(--accent);
		outline-offset: 2px;
		border-radius: 4px;
	}

	.grip:disabled {
		cursor: default;
		opacity: 0.15;
	}

	.grip:not(:disabled):active {
		cursor: grabbing;
	}

	.row-line.row-dragging {
		background: var(--accent-soft);
		border-radius: 6px;
	}

	.row-line.row-dragging .grip {
		opacity: 1;
	}

	/*
	 * **隙間を開けずに、行の内側へ線を引きます。**
	 * 隙間を開けるとそれより下の行が全部ずれ、
	 * **落とす位置はその行の位置から読んでいる**ので、答えが揺れます。
	 */
	.row-line.drop-before {
		box-shadow: inset 0 2px 0 0 var(--accent);
	}

	.row-line.drop-after {
		box-shadow: inset 0 -2px 0 0 var(--accent);
	}

	.row-line .row {
		flex: 1 1 auto;
		min-width: 0;
	}

	.list-head {
		display: flex;
		align-items: center;
		justify-content: space-between;
		gap: 0.4rem;
		padding: 0 0.3rem 0.15rem;
	}

	.list-head span {
		font-size: var(--text-body);
		font-weight: 700;
		color: var(--fg);
	}

	.list ul {
		list-style: none;
		margin: 0;
		padding: 0;
		overflow-y: auto;
		flex: 1;
		/* 一覧は数行ぶんより低くしない（潰れると何も選べない）。足りなければ列が巻き取る。 */
		min-height: 6rem;
		display: flex;
		flex-direction: column;
		gap: 1px;
	}

	.row {
		display: flex;
		flex-direction: column;
		/* **中央寄せにしない。**あとから足した `button { align-items: center }` が
		   ここにも当たり、列方向の flex なので全部が中央へ寄っていた。 */
		align-items: stretch;
		gap: 4px;
		width: 100%;
		text-align: left;
		background: transparent;
		border: 0;
		border-radius: 14px;
		/* **釦の既定（30px の錠剤）を打ち消す。**これはカードで、高さは中身で決まる。 */
		height: auto;
		box-shadow: none;
		padding: 12px;
		color: var(--fg);
		font: inherit;
		font-size: var(--text-body);
		cursor: pointer;
		transition:
			background var(--fast) var(--ease),
			border-color var(--fast) var(--ease),
			transform var(--fast) var(--ease);
	}

	.row:hover {
		background: var(--surface-2);
	}

	.row:active {
		transform: scale(0.99);
	}

	/* **選択の枠はその接続の印の色。** */
	.row.selected {
		background: var(--surface-2);
		/* 案: 選択は薄い塗り＋内側の輪。印の色を輪に薄く混ぜる。 */
		box-shadow: inset 0 0 0 1px color-mix(in srgb, var(--row-mark) 55%, var(--hairline-strong));
	}

	.row-top {
		display: flex;
		align-items: center;
		gap: 0.4rem;
	}

	/*
	 * **行の中身は、行の幅を超えない**（2026-12-22・文字を大きくしたとき）。
	 * 縦に並べる flex の子は中身の幅のまま並ぶので、字が大きいと
	 * 「柵なし · AI は読むだけ」が行の外へはみ出していました。
	 */
	.row > * {
		max-width: 100%;
		min-width: 0;
	}

	/* **消す口。**目立たせませんが、**探さなくても見つかる**所に置きます。 */
	.forget {
		margin-left: 0.4rem;
		border: 0;
		background: var(--shell-bg);
		border-radius: var(--r-pill);
		padding: 0 12px;
		font: inherit;
		font-size: var(--text-sm);
		color: var(--fg-muted);
		cursor: pointer;
		box-shadow: inset 0 0 0 1px var(--hairline-strong);
		height: var(--control-h);
	}

	.chip {
		width: 7px;
		height: 7px;
		border-radius: 2px;
		border: 1px solid;
		flex: none;
	}

	.row-name {
		flex: 1;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
		font-weight: 500;
	}

	.row-tag {
		font-size: var(--text-xs);
		font-weight: 700;
		border: 0;
		border-radius: var(--r-pill);
		padding: 2px 8px;
		background: color-mix(in srgb, currentColor 14%, transparent);
		flex: none;
	}

	.row-id {
		font-family: var(--font-mono);
		font-size: var(--text-sm);
		color: var(--fg-faint);
		padding-left: 0.68rem;
	}

	/* 仕切り。掴めることが見た目で分かるように、中央に細い印を出す。 */
	.splitter {
		position: relative;
		cursor: col-resize;
		background: transparent;
		border: none;
		padding: 0;
		align-self: stretch;
	}

	.splitter::after {
		content: '';
		position: absolute;
		inset: 25% 50% 25% 50%;
		width: 2px;
		margin-left: -1px;
		border-radius: var(--r-pill);
		background: var(--hairline-strong);
		transition: background var(--fast) var(--ease);
	}

	.splitter:hover::after,
	.splitter:focus-visible::after,
	.manager.dragging .splitter::after {
		background: var(--accent);
		inset: 8% 50% 8% 50%;
	}

	.splitter:focus-visible {
		/* 透明の輪を残す。普段は見えず、ハイコントラスト（強制色）では OS の色で描かれる（影は強制色で消える）。 */
		outline: 2px solid transparent;
	}

	.manager.dragging {
		user-select: none;
	}

	label {
		display: flex;
		flex-direction: column;
		gap: 6px;
	}

	/* **大文字化しない。**日本語ラベルの中のラテン文字まで大文字になり、
	   「空なら ssh-agent」が「空なら SSH-AGENT」になってしまう。 */
	label > span {
		display: flex;
		align-items: center;
		gap: 0.3rem;
		font-size: var(--text-sm);
		color: var(--fg-faint);
	}

	/* **丸と四角（radio / checkbox）には当てない。**40px の輪が付いて、細い縦線に見えました。 */
	input:not([type='radio']):not([type='checkbox']),
	textarea {
		font: inherit;
		font-size: var(--text-control);
		color: var(--fg);
		background: var(--surface-input);
		border: 0;
		border-radius: var(--r-control);
		/* 案: 高さ 40px・左右 12px・内側の輪。線ではなく輪。 */
		height: 40px;
		padding: 0 12px;
		box-sizing: border-box;
		box-shadow: inset 0 0 0 1px var(--hairline-strong);
		transition: box-shadow var(--fast) var(--ease);
	}

	textarea {
		height: auto;
		min-height: 64px;
		padding: 10px 12px;
		font-family: var(--font-mono);
		line-height: 1.6;
		resize: vertical;
	}

	input:not([type='radio']):not([type='checkbox']):focus,
	textarea:focus {
		/* 透明の輪を残す。普段は見えず、ハイコントラスト（強制色）では OS の色で描かれる（影は強制色で消える）。 */
		outline: 2px solid transparent;
		box-shadow:
			inset 0 0 0 1px var(--accent),
			0 0 0 3px var(--accent-soft);
	}

	input:disabled {
		opacity: 0.55;
	}

	small {
		color: var(--fg-faint);
		font-size: var(--text-sm);
		line-height: 1.65;
	}

	.pair {
		display: grid;
		grid-template-columns: 1fr 96px;
		gap: 0.65rem;
	}

	/* --- 繋ぎ方の選択（Issue #7） --- */

	.auth {
		display: flex;
		flex-direction: column;
		gap: 8px;
		margin: 0;
		padding: 0;
		border: 0;
	}

	.auth legend {
		font-size: var(--text-sm);
		color: var(--fg-faint);
		padding: 0;
		margin-bottom: 2px;
	}

	/* 案: 3 つを 1 つの錠剤の中に並べる。 */
	.auth-choices {
		display: inline-flex;
		gap: 2px;
		padding: 4px;
		border-radius: var(--r-pill);
		background: var(--surface-input);
		box-shadow: inset 0 0 0 1px var(--hairline-strong);
		align-self: flex-start;
		/* 折らない・幅は中身で決める（WebKit で 3 つ目が下に落ちた） */
		flex-wrap: nowrap;
		width: max-content;
	}

	/* **選んだものが見て分かること。**色だけに頼らず、枠も変えます
	   （指針 §9「色を唯一の手がかりにしない」）。 */
	.auth-choice {
		display: inline-flex;
		/* **`label` の既定（列方向）を打ち消す。**丸と言葉は横に並べる。 */
		flex-direction: row;
		align-items: center;
		gap: 0.35rem;
		font-size: var(--text-control);
		color: var(--fg-control);
		height: var(--control-h);
		padding: 0 var(--control-px);
		border: 0;
		border-radius: var(--r-pill);
		cursor: pointer;
		/* **折り返させない。**`ssh-agent` が 2 行に割れて読めませんでした（実機）。 */
		white-space: nowrap;
		position: relative;
		/* 縮めない。縮むと選んだ札の文字が右端で切れます（実機の写真で判明）。 */
		flex: none;
		min-width: max-content;
	}

	.auth-choice input {
		/* 既定の丸を小さく。**言葉の方を読ませる。** */
		margin: 0;
		flex: 0 0 auto;
		position: absolute;
		width: 1px;
		height: 1px;
		opacity: 0;
		pointer-events: none;
	}

	/* 選んだものは地と字を入れ替える（案）。色だけに頼らない。 */
	.auth-choice.on {
		background: var(--selected);
		color: var(--selected-fg);
		font-weight: 700;
	}

	/*
	 * **柵の行**（UI 案・2026-10-21／D22）。
	 *
	 * 柵が在るときだけ橙（AI の色）で主張します。
	 * **空のときは色を付けません** —— 既定が空なので、
	 * そこを警告色にすると**一覧が全部光ります。**
	 */
	.row-fence {
		display: inline-flex;
		align-items: center;
		gap: 0.22rem;
		font-size: var(--text-xs);
		color: var(--fg-faint);
		min-width: 0;
		flex-wrap: wrap;
		/* 文は札の中で地のまま並ぶので、語の途中で折れないと字の幅の広い書体で行の外へ出る。 */
		overflow-wrap: anywhere;
	}

	.row-fence.open {
		color: var(--warning);
	}

	/* 最初の 1 本だけ出す。**全部並べると行が伸びて一覧が読めません。** */
	.row-fence-first {
		font-family: var(--font-mono);
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
		min-width: 0;
	}

	/* --- `~/.ssh/config` からの取り込み（UI 案・4 枚目） --- */

	.import-bar {
		display: flex;
		padding: 0 0.2rem 0.3rem;
	}

	.import-none,
	.import-found {
		margin: 0 0.2rem 0.3rem;
		font-size: var(--text-sm);
		color: var(--fg-dim);
		line-height: 1.5;
	}

	.import-list {
		list-style: none;
		margin: 0 0 0.4rem;
		padding: 0;
		max-height: 10rem;
		overflow-y: auto;
	}

	.import-list li {
		display: flex;
		align-items: baseline;
		gap: 0.35rem;
		padding: 0.16rem 0.2rem;
		border-bottom: 1px solid var(--hairline);
		min-width: 0;
	}

	.import-id {
		font-size: var(--text-sm);
		font-weight: 600;
		flex: none;
	}

	/* もう在る名前。**押せないことを、押せない所で言う。** */
	.import-here {
		flex: none;
		font-size: var(--text-xs);
		color: var(--fg-faint);
	}

	/* **どこへ繋ぐのかを出す。**名前だけだと、どのサーバーか分かりません。 */
	.import-where {
		flex: 1 1 auto;
		min-width: 0;
		font-family: var(--font-mono);
		font-size: var(--text-xs);
		color: var(--fg-dim);
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}

	.mark-row {
		display: flex;
		align-items: flex-start;
		gap: 1.1rem;
		flex-wrap: wrap;
	}

	.mark-row .tag input {
		width: 11rem;
	}

	/* **2 行 × 8。**flex の中で潰れないよう幅を固定する。 */
	.swatches {
		display: grid;
		grid-template-columns: repeat(8, 28px);
		gap: 8px;
		width: max-content;
		flex: none;
	}

	.swatch {
		width: 28px;
		height: 28px;
		padding: 0;
		border-radius: 9px;
		border: 0;
		cursor: pointer;
		transition: transform var(--fast) var(--ease);
	}

	.swatch:hover {
		transform: scale(1.12);
	}

	.swatch.picked {
		box-shadow:
			0 0 0 2px var(--surface),
			0 0 0 4px var(--fg);
	}

	.clear-mark {
		/* 文字だけの釦。**錠剤の既定（高さ・塗り・輪）を打ち消す。** */
		height: auto;
		/* **押せる大きさは 24px から**（WCAG 2.2）。WebKit では 15px だった（見栄えの検め 2026-10-26）。 */
		display: inline-flex;
		align-items: center;
		min-height: 24px;
		padding: 0;
		background: none;
		box-shadow: none;
		color: var(--fg-muted);
		text-decoration: underline;
		text-underline-offset: 3px;
		/* **2 行に折らない**（英語の `No mark` で折れて、色見本と重なっていました）。 */
		white-space: nowrap;
		align-self: flex-start;
		margin-top: 0.3rem;
		font-size: var(--text-sm);
		background: none;
		border: none;
		color: var(--fg-faint);
		text-decoration: underline;
		text-underline-offset: 3px;
		padding: 0;
		cursor: pointer;
	}

	.actions {
		display: flex;
		align-items: center;
		gap: 0.5rem;
		margin-top: 0.35rem;
		flex-wrap: wrap;
	}

	button {
		display: inline-flex;
		align-items: center;
		gap: 0.35rem;
		font: inherit;
		font-size: var(--text-control);
		color: var(--fg);
		/* 案: 釦は錠剤・高さ 30px・薄い塗り＋内側の輪 */
		background: var(--shell-bg);
		border: 0;
		box-shadow: inset 0 0 0 1px var(--hairline-strong);
		height: var(--control-h);
		padding: 0 var(--control-px);
		border-radius: var(--r-pill);
		cursor: pointer;
		transition:
			transform var(--fast) var(--ease),
			background var(--fast) var(--ease);
	}

	button:hover {
		background: var(--surface);
	}

	button:active {
		transform: scale(0.97);
	}

	button:disabled {
		opacity: 0.45;
		cursor: default;
		box-shadow: none;
	}

	button:focus-visible {
		outline: 2px solid var(--accent);
		outline-offset: 2px;
	}

	/* 主ボタン。**矢印を裸で置かず、丸の中に入れる。** */
	.cta {
		display: inline-flex;
		align-items: center;
		gap: 0.55rem;
		/* 案: 主釦は地と字の反転・高さ 36px・右端に丸い印。 */
		background: var(--selected);
		color: var(--selected-fg);
		height: 36px;
		padding: 0 6px 0 18px;
		font-weight: 700;
		box-shadow: none;
	}

	.cta:hover {
		background: var(--selected);
		opacity: 0.92;
	}

	.cta-icon {
		display: inline-flex;
		align-items: center;
		justify-content: center;
		width: 22px;
		height: 22px;
		border-radius: var(--r-pill);
		background: var(--selected-fg);
		color: var(--selected);
		font-size: var(--text-sm);
		transition: transform var(--fast) var(--ease);
	}

	.cta:hover .cta-icon {
		transform: translateX(2px) scale(1.06);
	}

	.danger {
		color: var(--danger);
		border-color: color-mix(in srgb, var(--danger) 40%, transparent);
	}

	.empty,
	.path {
		font-size: var(--text-sm);
		color: var(--fg-faint);
	}

	/*
	 * **止めている理由は、エラーの色で出す**（#32・オーナーの依頼）。
	 *
	 * ここは `--fg-faint`（薄い灰色）でした。**文言は出ていたのに、
	 * エラーだと一目で分からない**という報告の、直接の原因です。
	 */
	.blocker {
		display: inline-flex;
		align-items: center;
		gap: 0.25rem;
		font-size: var(--text-sm);
		color: var(--danger);
	}

	/* **問題のある欄そのものを示す。**文言を探しに行かなくて済むように。 */
	input.invalid {
		border-color: var(--danger);
		background: var(--danger-soft);
	}

	.path {
		font-family: var(--font-mono);
		font-size: var(--text-xs);
		word-break: break-all;
		margin: 0;
		padding: 0.3rem 0.3rem 0;
		border-top: 1px solid var(--hairline);
	}

	.empty {
		padding: 0.5rem 0.35rem;
	}

	.conflict,
	.confirm {
		margin: 0;
		padding: 0.55rem 0.7rem;
		border-radius: var(--r-control);
		font-size: var(--text-control);
		line-height: 1.7;
	}

	.confirm {
		background: var(--danger-soft);
		color: var(--danger);
	}
	/* **失敗ではありません。**人はまだ何も間違えていない。 */
	.conflict {
		background: var(--warning-soft);
		color: var(--warning);
	}

	/* 鍵の判定を出す 1 行（D28）。**普段は情報、駄目なときだけ強く。** */
	.key-row {
		display: flex;
		align-items: center;
		gap: 0.35rem;
	}

	.key-row input {
		flex: 1 1 auto;
		min-width: 0;
	}

	.key-note {
		display: inline-flex;
		align-items: center;
		gap: 0.25rem;
		color: var(--fg-muted);
	}

	.key-note.bad {
		color: var(--danger);
	}

	.confirm-actions {
		display: inline-flex;
		gap: 0.4rem;
		margin-left: 0.5rem;
	}
	.import-bar button {
		white-space: nowrap;
	}
</style>
