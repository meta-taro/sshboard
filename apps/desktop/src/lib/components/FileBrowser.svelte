<script lang="ts">
	/**
	 * ファイルの面。**副ユーザー（SFTP / Tera Term の使い手）の既定の画面**（PRD §1）。
	 *
	 * 左が手元、右がサーバー。**AI を一度も使わなくても、ここだけで仕事になること。**
	 * 上げるのは人の操作なので、書き込みの囲い（D22）はかかりません。
	 */
	import { invoke } from '@tauri-apps/api/core';
	import { getCurrentWebview } from '@tauri-apps/api/webview';
	import { open as openDialog } from '@tauri-apps/plugin-dialog';
	import { onMount } from 'svelte';

	import Icon from './Icon.svelte';
	import ConnectPanel from '$lib/components/ConnectPanel.svelte';
	import Toast from './Toast.svelte';
	import FailureNote from './FailureNote.svelte';
	import RemoteFileActions from './RemoteFileActions.svelte';
	import TransferQueue from './TransferQueue.svelte';
	import { isLastOfBatch, type QueueItem } from '$lib/transfer-queue';
	import type { Connection } from '$lib/connections';
	import { i18n } from '$lib/i18n/i18n.svelte';
	import { isComposingKey } from '$lib/ime';
	import { shownFailure, type ShownFailure } from '$lib/screen-failure';
	import {
		back as histBack,
		canBack,
		canForward,
		createHistory,
		current as histCurrent,
		forward as histForward,
		visit,
		type History
	} from '$lib/history';
	import { mirrorMove, type Move } from '$lib/sync-browse';
	import {
		clampPaneRatio,
		DEFAULT_PANE_RATIO,
		loadPaneRatio,
		MIN_PANE_RATIO,
		savePaneRatio
	} from '$lib/splitter.svelte';
	import {
		baseName,
		humanSize,
		joinPath,
		localJoin,
		parentOf,
		session,
		type Listed
	} from '$lib/session.svelte';
	import {
		filesRequest,
		takeFilesRequest,
		type FilesRequest
	} from '$lib/files-request.svelte';

	/** 印の色をタブへ出すためだけに持ちます。**繋ぐのは `ConnectPanel` の仕事。** */
	let registered = $state<Connection[]>([]);

	/**
	 * **いま出ている一覧の場所。**操作（落とす・消す・名前を変える・作る）はここへ送る。
	 *
	 * **読み直しが通ったときだけ変わります。**場所の欄（`remoteDraft`）とは別です ——
	 * 欄をそのまま使っていた頃、打っただけで Enter を押す前に［消す］を押すと、
	 * 一覧に出ていないフォルダの同じ名前が消えました。
	 */
	let remotePath = $state('.');
	/** 場所の欄に打っているもの。**下書き。**Enter か［↻］で読みに行く。 */
	let remoteDraft = $state('.');
	/** 最後に読みに行った場所（読めなかったときも）。**［↑］はここから上がる。** */
	let lastTried = '.';
	/** 読み直しの通し番号。**遅れて届いた古い返事を捨てるため。** */
	let refreshSeq = 0;
	/** 道のり（戻る／進む）が、どの接続のものか。**接続が変わったら持ち越さない。** */
	let histOn: string | null = null;
	let entries = $state<Listed[]>([]);
	let loading = $state(false);

	/**
	 * いま出ている一覧を、**どの接続で読んだか。**
	 *
	 * サーバー側の操作は、画面の宛先ではなく**これを名指しして**送ります。
	 * 宛先は AI も動かせるので、パスだけ送ると、人が見ている台と違う台で
	 * 同じパスが消える・上書きされる。**読み直している間と、読めなかったあとは `null`**
	 * （どの台の一覧でもないものへは、何も送らない）。
	 */
	let listedOn = $state<string | null>(null);

	/** 手元の現在地と中身。**右と同じ形で持つ**（並べたときに揃うように）。 */
	let localPath = $state('');
	let localParent = $state<string | null>(null);
	let localEntries = $state<Listed[]>([]);

	/** 上げる待ちの手元のファイル。**パスだけを持つ**（中身は Rust 側で読む）。 */
	let staged = $state<string[]>([]);

	/**
	 * 落とす待ちのサーバー側のファイル。**名前だけ**を持ちます。
	 *
	 * 絶対パスにせず名前で持つのは、**いま見えている階層のものしか落とさない**ため。
	 * 階層を移ったら捨てます（別の場所の同じ名前を落としてしまわないように）。
	 */
	let pickedRemote = $state<string[]>([]);

	/**
	 * 手元にある同じ名前を上書きしてよいか。**既定は否**（product-baseline §13）。
	 *
	 * **1 回ごとに戻します。**一度承認された操作が、次も承認されているとは限らない。
	 */
	let overwrite = $state(false);
	let dropping = $state(false);
	let newDirName = $state('');
	let notice = $state<string | null>(null);
	let failure = $state<ShownFailure | null>(null);

	/** 断られた理由を、表示の言語の文にして帯へ出す（Issue #35）。 */
	function fail(error: unknown) {
		failure = shownFailure(error, (key, vars) => i18n.t(key, vars));
	}

	const connected = $derived(session.open !== null);

	/** 接続を足す一覧を出すか。**開いていないときは常に出す。** */
	let addingAnother = $state(false);
	const showPicker = $derived(session.all.length === 0 || addingAnother);

	async function loadRegistered() {
		try {
			registered = await invoke<Connection[]>('connections_list');
		} catch (error: unknown) {
			// **握り潰さない。**色が出ないだけなので画面は止めませんが、理由は出します。
			failure = { text: i18n.t('err.list', { detail: String(error) }), detail: null };
		}
	}

	/** その接続の印の色。**タブにも出す**（どれが本番かをタブで見分けるため）。 */
	function markOf(id: string): string {
		const entry = registered.find((held) => held.id === id);
		return entry?.color ? `var(--mark-${entry.color})` : 'transparent';
	}

	/* --- 戻る／進む・同期移動 --- */

	/**
	 * 左右それぞれの道のり。**別々に持ちます。**
	 * 片方で戻ったらもう片方も戻る、という作りは混乱の元でした（実装前に却下）。
	 */
	let localHist = $state<History>(createHistory(''));
	let remoteHist = $state<History>(createHistory('.'));

	/** 履歴で飛んでいる最中は、履歴へ積まない。**押すたびに増えていく事故を防ぐ。** */
	let navigating = false;

	/** 左右を連れて歩くか。**既定は切**（勝手に付いてくると驚く）。 */
	let syncBrowse = $state(false);

	/** 手元の区切り。Windows は `\\`。 */
	const localSeparator = $derived(localPath.includes('\\') ? '\\' : '/');

	/** もう片方を、同じ「動き」で連れて行く。 */
	async function mirror(from: 'local' | 'remote', move: Move) {
		if (!syncBrowse) return;
		if (from === 'local') {
			if (!connected) return;
			const next = mirrorMove(remotePath, move, '/');
			if (next === null || next === remotePath) return;
			await refresh(next);
		} else {
			const next = mirrorMove(localPath, move, localSeparator);
			if (next === null || next === localPath) return;
			await loadLocal(next);
		}
	}

	async function localBack() {
		if (!canBack(localHist)) return;
		navigating = true;
		localHist = histBack(localHist);
		await loadLocal(histCurrent(localHist));
		navigating = false;
	}

	async function localForward() {
		if (!canForward(localHist)) return;
		navigating = true;
		localHist = histForward(localHist);
		await loadLocal(histCurrent(localHist));
		navigating = false;
	}

	async function remoteBack() {
		if (!canBack(remoteHist) || !connected) return;
		navigating = true;
		remoteHist = histBack(remoteHist);
		await refresh(histCurrent(remoteHist));
		navigating = false;
	}

	async function remoteForward() {
		if (!canForward(remoteHist) || !connected) return;
		navigating = true;
		remoteHist = histForward(remoteHist);
		await refresh(histCurrent(remoteHist));
		navigating = false;
	}

	/**
	 * マウスの「戻る／進む」。**押しても戻らない**と言われた所です。
	 *
	 * `button` の 3 が戻る、4 が進む。**`auxclick` ではなく `pointerdown`**
	 * で拾います（WebView によっては `auxclick` が来ない）。
	 * どちらのペインの上で押したかで、動かす側を変えます。
	 */
	function onSideButton(event: PointerEvent, side: 'local' | 'remote') {
		if (event.button !== 3 && event.button !== 4) return;
		event.preventDefault();
		const goBack = event.button === 3;
		if (side === 'local') {
			void (goBack ? localBack() : localForward());
		} else {
			void (goBack ? remoteBack() : remoteForward());
		}
	}

	/**
	 * キーボード。**OS の慣習どおり**にします（覚えなくても手が知っている）。
	 *
	 * - `Alt + ←` / `Alt + →` … 戻る／進む
	 * - `Alt + ↑` … 1 つ上へ
	 * - `F5` … 読み直す
	 *
	 * **どちらのペインを動かすかは、いま焦点がある側**で決めます。
	 * 焦点が無ければ、繋がっていればサーバー側、居なければ手元。
	 */
	function onKey(event: KeyboardEvent) {
		const inField =
			event.target instanceof HTMLElement &&
			(event.target.tagName === 'INPUT' || event.target.tagName === 'TEXTAREA');

		if (event.key === 'F5') {
			event.preventDefault();
			// **最後に読みに行った所を読み直す**（読めなかった場所の読み直しも含めて）。
			void (connected ? refresh(lastTried) : loadLocal(localPath));
			return;
		}
		if (!event.altKey || inField) return;

		const side = focusedSide();
		if (event.key === 'ArrowLeft') {
			event.preventDefault();
			void (side === 'local' ? localBack() : remoteBack());
		} else if (event.key === 'ArrowRight') {
			event.preventDefault();
			void (side === 'local' ? localForward() : remoteForward());
		} else if (event.key === 'ArrowUp') {
			event.preventDefault();
			void (side === 'local' ? localUp() : goUp());
		}
	}

	function focusedSide(): 'local' | 'remote' {
		const active = document.activeElement;
		if (active instanceof HTMLElement && active.closest('[data-side="remote"]')) return 'remote';
		if (active instanceof HTMLElement && active.closest('[data-side="local"]')) return 'local';
		return connected ? 'remote' : 'local';
	}

	/** 手元でフォルダへ入る。**サーバー側の `enter` と対になる。** */
	async function enterLocal(name: string) {
		await loadLocal(localJoin(localPath, name));
		await mirror('local', { kind: 'into', name });
	}

	/** 手元で 1 つ上へ。**サーバー側の `goUp` と対になる。** */
	async function localUp() {
		if (localParent === null) return;
		await loadLocal(localParent);
		await mirror('local', { kind: 'up' });
	}

	/** 手元を読む。**繋がっていなくても使える**（左は手元だけの話）。 */
	async function loadLocal(path?: string) {
		try {
			const listing = await invoke<{
				path: string;
				parent: string | null;
				entries: Listed[];
			}>('local_list_dir', { path: path ?? null });
			localPath = listing.path;
			localParent = listing.parent;
			localEntries = listing.entries;
			// **履歴で飛んでいる最中は積まない。**積むと戻るたびに増えます。
			if (!navigating) localHist = visit(localHist, listing.path);
		} catch (error: unknown) {
			fail(error);
		}
	}

	/** 選んでいるか。**選択は絶対パスで持つ**（別の階層へ移っても消えない）。 */
	function isStaged(name: string): boolean {
		return staged.includes(localJoin(localPath, name));
	}

	function toggle(name: string) {
		const full = localJoin(localPath, name);
		staged = staged.includes(full) ? staged.filter((h) => h !== full) : [...staged, full];
	}

	async function disconnect(id?: string) {
		try {
			await invoke('session_disconnect', { id: id ?? null });
			await session.refresh();
			entries = [];
			notice = null;
			// **残っている接続があれば、そちらを読み直す。**画面が空のままにしない。
			if (session.open) await refresh();
		} catch (error: unknown) {
			fail(error);
		}
	}

	/** タブを押した。**宛先を変えて、その場所を読み直す。** */
	async function switchTo(id: string) {
		if (id === session.activeId) return;
		try {
			await session.focus(id);
			await refresh('.');
		} catch (error: unknown) {
			fail(error);
		}
	}

	/**
	 * サーバー側を読む。**通ったときだけ、その場所が「いま見ている階層」になる。**
	 *
	 * 場所を渡さなければ、いま出ている階層を読み直します。
	 */
	async function refresh(path: string = remotePath) {
		// **いちばん新しい呼び出しだけが、画面を書き換える。**
		// 遅い返事があとから届いて新しい一覧を上書きすると、
		// 人は新しい場所だと思って、古い場所のものを操作します。
		const seq = ++refreshSeq;
		const isLatest = () => seq === refreshSeq;
		// **繋がっていないなら、古い警告も古い一覧も残さない**（Issue #8）。
		//
		// 以前はここで素通りしており、**前に出た警告が消えないまま残りました。**
		// 「繋がっているのに『繋がっていません』と出続ける」の片側がこれです。
		const target = session.activeId;
		// **読み直す間は、どの台の一覧でもない。**古い一覧のまま操作を送らせない。
		listedOn = null;
		if (!connected || target === null) {
			failure = null;
			entries = [];
			return;
		}
		// **接続が変わったら、道のりは持ち越さない。**前の接続の場所へ「戻る」と、
		// この接続に在るとは限らない場所を読みに行きます。
		if (target !== histOn) {
			remoteHist = createHistory('.');
			histOn = target;
		}
		lastTried = path;
		remoteDraft = path;
		loading = true;
		failure = null;
		// **一覧を読み直したら選択は捨てる。**名前で持っているので、
		// 階層が変われば同じ名前が別のファイルを指す。
		pickedRemote = [];
		try {
			const listed = await invoke<Listed[]>('remote_list_dir', {
				connection: target,
				path
			});
			if (!isLatest()) return;
			entries = listed;
			remotePath = path;
			listedOn = target;
			if (!navigating) remoteHist = visit(remoteHist, path);
		} catch (error: unknown) {
			if (!isLatest()) return;
			// **古い一覧を残さない**（Issue #8）。
			//
			// 残すと、**読めなかった場所に、前の場所の中身が出たまま**になります。
			// 「エラーは出ているのに一覧は正常に見える」という、
			// **画面が実態とずれる一番悪い形**でした。
			entries = [];
			fail(error);
			// **画面の思い込みではなく、本当の状態を取り直す。**
			// 繋がっていないと言われたなら、まず事実を確かめます
			// （AI 側が切っていた、という筋も含めて）。
			await session.refresh();
		} finally {
			if (isLatest()) loading = false;
		}
	}

	/** サーバー側のファイルを選ぶ／外す。**押した階層のものだけ。** */
	function toggleRemote(name: string) {
		pickedRemote = pickedRemote.includes(name)
			? pickedRemote.filter((held) => held !== name)
			: [...pickedRemote, name];
	}

	/**
	 * 選んだものを、落とす列に並べる。**いま左に見えているディレクトリへ入ります。**
	 *
	 * 並べたらすぐ返ります（進み具合と取り消しは、下の列に出ます）。
	 * 同じ名前が手元にあるときは、上書きを選んでいない限り、並べる前に Rust 側が断ります。
	 */
	async function download() {
		const connection = listedOn;
		if (pickedRemote.length === 0 || !connected || connection === null) return;
		failure = null;
		notice = null;
		try {
			await invoke('remote_download', {
				connection,
				names: pickedRemote,
				remoteDir: remotePath,
				localDir: localPath,
				overwrite
			});
			pickedRemote = [];
		} catch (error: unknown) {
			fail(error);
		} finally {
			// **上書きの許しは 1 回きり。**押しっぱなしにさせない（§13）。
			overwrite = false;
		}
	}

	async function enter(name: string) {
		await refresh(remotePath === '.' ? name : joinPath(remotePath, name));
		await mirror('remote', { kind: 'into', name });
	}

	async function goUp() {
		// **最後に読みに行った所から上がる。**読めなかった場所からも、一つ上へ抜けられる。
		await refresh(parentOf(lastTried));
		await mirror('remote', { kind: 'up' });
	}

	async function pickFiles() {
		try {
			const picked = await openDialog({ multiple: true, directory: false });
			if (!picked) return;
			stage(Array.isArray(picked) ? picked : [picked]);
		} catch (error: unknown) {
			fail(error);
		}
	}

	/** 同じものを二度並べない。**押すたびに増えるのは事故のもと。** */
	function stage(paths: string[]) {
		const merged = [...staged];
		for (const path of paths) if (!merged.includes(path)) merged.push(path);
		staged = merged;
	}

	function unstage(path: string) {
		staged = staged.filter((held) => held !== path);
	}

	/** 上げ待ちを、上げる列に並べる。**並べたらすぐ返ります。** */
	async function upload() {
		const connection = listedOn;
		if (staged.length === 0 || !connected || connection === null) return;
		failure = null;
		notice = null;
		try {
			await invoke('remote_upload', {
				connection,
				localPaths: staged,
				remoteDir: remotePath
			});
			staged = [];
		} catch (error: unknown) {
			fail(error);
		}
	}

	/**
	 * 列の 1 件が終わったとき。**動いたものが見えるように、一覧を読み直します。**
	 *
	 * 上げた分は、いま出ている一覧の場所へ入ったものだけ。その場所へ上げる分が
	 * **全部終わってから 1 回**読み直します（1 件ごとだと、選びかけのものがそのたびに外れる）。
	 */
	function onTransferSettled(item: QueueItem, all: readonly QueueItem[]) {
		if (item.state !== 'done') return;
		if (item.direction === 'down') {
			void loadLocal(localPath);
			return;
		}
		const shownHere = item.connection === listedOn && item.remoteDir === remotePath;
		if (shownHere && isLastOfBatch(item, all)) void refresh();
	}

	/** 名前を変えた・消したあと。**選びを外す**（同じ名前を次の操作へ持ち越さない）。 */
	async function afterRemoteChange(message: string) {
		failure = null;
		notice = message;
		pickedRemote = [];
		await refresh();
	}

	async function makeDir() {
		const name = newDirName.trim();
		const connection = listedOn;
		if (!name || !connected || connection === null) return;
		failure = null;
		try {
			await invoke('remote_ensure_dir', { connection, path: joinPath(remotePath, name) });
			newDirName = '';
			await refresh();
		} catch (error: unknown) {
			fail(error);
		}
	}

	/* --- 左右の取り分（掴んで動かす・ダブルクリックで真ん中） --- */

	let panes: HTMLElement | undefined = $state();
	let paneRatio = $state(DEFAULT_PANE_RATIO);
	let draggingPanes = $state(false);

	function applyRatio(next: number) {
		paneRatio = clampPaneRatio(next);
		savePaneRatio(paneRatio);
	}

	function startPaneDrag(event: PointerEvent) {
		draggingPanes = true;
		(event.currentTarget as HTMLElement).setPointerCapture(event.pointerId);
	}

	function onPaneDrag(event: PointerEvent) {
		if (!draggingPanes || !panes) return;
		const box = panes.getBoundingClientRect();
		if (box.width <= 0) return;
		applyRatio((event.clientX - box.left) / box.width);
	}

	function endPaneDrag(event: PointerEvent) {
		draggingPanes = false;
		(event.currentTarget as HTMLElement).releasePointerCapture(event.pointerId);
	}

	/** **ダブルクリックで真ん中へ戻す。** */
	function resetRatio() {
		applyRatio(DEFAULT_PANE_RATIO);
	}

	/** 掴めない人のために、矢印キーでも動かせるようにする（接続管理と同じ作り）。 */
	function onPaneSplitterKey(event: KeyboardEvent) {
		const step = event.shiftKey ? 0.05 : 0.02;
		if (event.key === 'ArrowLeft') applyRatio(paneRatio - step);
		else if (event.key === 'ArrowRight') applyRatio(paneRatio + step);
		else if (event.key === 'Home' || event.key === 'Enter') resetRatio();
		else return;
		event.preventDefault();
	}

	/**
	 * **宛先が決まったら、サーバー側を読む**（2026-09-18 に実機で踏みました）。
	 *
	 * `onMount` は手元だけ読んでいて、**サーバー側は一度も読まれませんでした。**
	 * 接続を開いて［ファイル］を開くと「空です」と出る —— 実際には 6 件在るのに。
	 *
	 * しかも**タブが 1 本だけだと押しても何も起きません**
	 * （`switchTo` は `id === session.activeId` で素通りする）ので、
	 * **人は F5 か［↻］を押すまで、空だと信じることになります。**
	 *
	 * ここを `session.activeId` に繋いでおくと、
	 * **人がタブを押したときも、AI が宛先を動かしたときも**追いつきます。
	 */
	let lastRead: string | null = null;

	/**
	 * **AI が「この接続のこのフォルダを開いて」と頼んだ**（`show_view files`・2026-11-13）。
	 *
	 * 下の「宛先が変わったら読み直す」より**先に**置きます。先に `lastRead` を埋めておかないと、
	 * 宛先が変わった所で `remotePath` が `.` へ戻され、頼まれたフォルダが上書きされます。
	 */
	$effect(() => {
		if (!filesRequest.pending) return;
		const asked = takeFilesRequest();
		if (asked) void openAsked(asked);
	});

	async function openAsked(asked: FilesRequest) {
		lastRead = asked.connectionId;
		try {
			// 場所の指定が無ければ、同じ接続なら今の階層のまま、別の接続なら入った所から。
			const sameConnection = asked.connectionId === session.activeId;
			if (!sameConnection) await session.focus(asked.connectionId);
			await refresh(asked.path || (sameConnection ? remotePath : '.'));
			// **選ぶだけ。**落とすのは人が［ダウンロード］を押したとき。
			const name = asked.select;
			if (!name) return;
			const found = entries.find((entry) => entry.name === name);
			if (found && !found.isDir) pickedRemote = [name];
			scrollToEntry(name);
		} catch (error: unknown) {
			fail(error);
		}
	}

	/** 選んだ物が見える所まで動かす。**人が探さずに済むように。** */
	function scrollToEntry(name: string) {
		requestAnimationFrame(() => {
			const row = document.querySelector<HTMLElement>(
				`[data-remote-entry="${CSS.escape(name)}"]`
			);
			row?.scrollIntoView({ block: 'nearest' });
		});
	}

	$effect(() => {
		const target = session.activeId;
		if (!target || target === lastRead) return;
		lastRead = target;
		void refresh('.');
	});

	onMount(() => {
		paneRatio = loadPaneRatio();
		const stops: Array<() => void> = [];
		loadRegistered();
		loadLocal();
		// **接続状態の購読はここに置きません**（Issue #8）。
		//
		// この部品はファイルのタブでしか描かれないので、ここが持つと
		// **別のタブへ移った瞬間に更新が止まり、画面が実態とずれます。**
		// 持ち主は `+layout.svelte` — 窓が開いている間ずっと生きている所です。

		// **ウィンドウへ放り込むのが、この層の慣れた操作**（WinSCP / FFFTP）。
		// ここで取れるのは実体のパスで、ブラウザの `File` とは違う。
		getCurrentWebview()
			.onDragDropEvent((event) => {
				if (event.payload.type === 'over') dropping = true;
				else if (event.payload.type === 'drop') {
					dropping = false;
					stage(event.payload.paths);
				} else dropping = false;
			})
			.then((stop) => stops.push(stop))
			.catch(() => {
				/* 放り込めないだけ。**選ぶボタンは動く。** */
			});

		return () => stops.forEach((stop) => stop());
	});
</script>

<svelte:window onkeydown={onKey} />

<section class="files" class:dropping>
	<!-- 開いている接続。**1 本残らずここに出る**（D25）。裏に持つ場所は無い。
	     **1 本も開いていないときは出しません** —— 見出しは下の選ぶ箱の上端に入ります
	     （見出しだけの箱が浮き、角がずれていた・2026-10-26）。 -->
	{#if session.all.length > 0}
	<div class="bar shell">
		<div class="core">
			{#if session.all.length > 0}
				<!--
					**タブの列ではなく、切り替えの釦の群れ**（2026-12-18・axe）。
					各接続の横に［切断］が並ぶので、タブの列（中にタブしか置けない）にすると
					読み上げが「列の中に知らない物がある」と読み違えます。
				-->
				<div class="conn-tabs" role="group" aria-label={i18n.t('tab.connections')}>
					{#each session.all as held (held.id)}
						<div
							class="conn-tab"
							class:active={held.id === session.activeId}
							style:--mark={markOf(held.id)}
						>
							<button
								type="button"
								aria-pressed={held.id === session.activeId}
								onclick={() => switchTo(held.id)}
								title={held.fingerprint}
							>
								<span class="mark-bar" aria-hidden="true"></span>
								<span class="who" data-secret>{held.name}</span>
								{#if held.tag}<span class="tag" data-secret>{held.tag}</span>{/if}
							</button>
							<button
								type="button"
								class="ghost close"
								onclick={() => disconnect(held.id)}
								title={i18n.t('files.disconnect')}
							>
								<!--
									**字で出す**（2026-11-12・オーナー「画面に［切断］ボタンがありません」）。
									絵だけでは、人から見て切る手段が見つかりませんでした。
								-->
								<Icon name="unplug" size={11} />
								<span class="close-label">{i18n.t('files.disconnect')}</span>
							</button>
						</div>
					{/each}
				</div>
				{#if session.open}
					<span class="scope" title={i18n.t('files.scope.help')}>
						{#if session.open.write.aiRoots.length > 0}
							<span data-secret
							>{i18n.t('files.scope.some', { roots: session.open.write.aiRoots.join(' , ') })}</span
						>
						{:else}
							{i18n.t('files.scope.none')}
						{/if}
					</span>
				{/if}
			{/if}

			{#if session.all.length > 0}
				<!--
					**言葉を出す**（Issue #9）。以前はアイコンだけで、説明が
					`title` と `aria-label` にしかありませんでした。
					**ツールチップは、触れる前の人には存在しないのと同じ**です
					（「2 台目に繋げるのかどうか分からず手が止まった」）。
					文言は既にある鍵をそのまま使います（11 言語ぶん訳が揃っている）。
				-->
				<button
					type="button"
					class="ghost add"
					onclick={() => (addingAnother = !addingAnother)}
					title={i18n.t('files.another')}
				>
					<Icon name="plus" size={13} />
					{i18n.t('files.another')}
				</button>
			{/if}
		</div>
	</div>
	{/if}

	<!--
		**繋ぐ、は 1 つの部品**（`ConnectPanel`）。端末の面でも同じものを出します。
		写して 2 か所に置くと、**片方だけ直る日**が来ます。
	-->
	{#if showPicker}
		<ConnectPanel
			heading={session.all.length === 0 ? i18n.t('files.choose') : undefined}
			onconnected={() => {
				addingAnother = false;
				void refresh('.');
			}}
		/>
	{/if}

	{#if failure}
		<FailureNote {failure} />
	{/if}
	

	<!--
		**左右を連れて歩く**（同期移動）。既定は切 — 勝手に付いてくると驚きます。
		絶対パスを合わせるのではなく、**同じ動きをもう片方でもする**作りです
		（手元が `C:\Users\me`・相手が `/srv/app` でも成立させるため）。
	-->
	<label class="sync">
		<input type="checkbox" bind:checked={syncBrowse} />
		{i18n.t('files.sync')}
		<span class="hint">{i18n.t('files.sync.how')}</span>
	</label>

	<div class="panes" bind:this={panes} style:--pane-ratio={paneRatio}>
		<!-- 手元。**右と同じ形にする。**どの階層から上げるのかが見えないと、
		     「どこからどこへ」が分からない（実際に分からなかった）。 -->
		<div
			class="pane shell"
			data-side="local"
			role="group"
			aria-label={i18n.t('files.local')}
			onpointerdown={(event) => onSideButton(event, 'local')}
		>
			<div class="core">
				<header>
					<Icon name="file" />
					<!-- **戻る／進む。**マウスの側面ボタン（3 / 4）と Alt+←→ でも同じことをします。 -->
					<button
						type="button"
						class="ghost nav"
						onclick={localBack}
						disabled={!canBack(localHist)}
						aria-label={i18n.t('files.back')}
						title={i18n.t('files.back')}
					>‹</button>
					<button
						type="button"
						class="ghost nav"
						onclick={localForward}
						disabled={!canForward(localHist)}
						aria-label={i18n.t('files.forward')}
						title={i18n.t('files.forward')}
					>›</button>
					<button
						type="button"
						class="ghost"
						onclick={localUp}
						disabled={!localParent}
						aria-label={i18n.t('files.up')}
						title={i18n.t('files.up')}
					>
						<Icon name="arrow-up" size={13} />
					</button>
					<input
						class="path"
						bind:value={localPath}
						onkeydown={(event) => {
							if (isComposingKey(event)) return;
							if (event.key === 'Enter') void loadLocal(localPath);
						}}
						aria-label={i18n.t('files.local')}
						spellcheck="false"
					/>
				</header>

				{#if localEntries.length === 0}
					<p class="empty">{i18n.t('files.emptydir')}</p>
				{:else}
					<ul class="list">
						{#each localEntries as entry (entry.name)}
							<li class:picked={!entry.isDir && isStaged(entry.name)} data-secret>
								<Icon name={entry.isDir ? 'folder' : 'file'} size={12} />
								{#if entry.isDir}
									<button
										type="button"
										class="link"
										onclick={() => enterLocal(entry.name)}
									>
										{entry.name}
									</button>
								{:else}
									<!-- **ファイルは押すと選ぶ。**選んだものが右へ上がる。 -->
									<button type="button" class="link plain" onclick={() => toggle(entry.name)}>
										{entry.name}
									</button>
								{/if}
								<span class="size">{entry.isDir ? '' : humanSize(entry.size)}</span>
								{#if !entry.isDir && isStaged(entry.name)}
									<span class="chosen-mark"><Icon name="check" size={11} /></span>
								{/if}
							</li>
						{/each}
					</ul>
				{/if}

				<footer class="stack">
					<!-- **どこへ送るかを、送るボタンの隣に出す。** -->
					<div class="sending">
						<button
							type="button"
							class="primary"
							onclick={upload}
							disabled={!connected || staged.length === 0 || loading}
						>
							<Icon name="upload" />
							{i18n.t('files.upload', { count: String(staged.length) })}
						</button>
						{#if connected}
							<span class="to" title={remotePath} data-secret>
								<Icon name="arrow-up" size={11} />
								{remotePath}
							</span>
						{/if}
					</div>
					<div class="staging">
						<!--
							**押した結果が見える場所に置く。**
							以前はパス欄の隣に無地の「＋」があり、
							**何が起きるのか分からない**と言われました（α の実機から）。
							上げ待ちの件数のすぐ隣なら、足した結果がその場で数字に出ます。
						-->
						<button type="button" class="ghost tiny" onclick={pickFiles}>
							<Icon name="plus" size={11} />
							{i18n.t('files.pick')}
						</button>
						{#if staged.length > 0}
							<button type="button" class="ghost tiny" onclick={() => (staged = [])}>
								{i18n.t('files.clear')}
							</button>
						{:else}
							<!-- **選び方を、選んでいないときだけ出す。**選べている人には邪魔。 -->
							<span class="hint">{i18n.t('files.pick.how')}</span>
						{/if}
					</div>
				</footer>
			</div>
		</div>

		<!--
			左右の取り分。**掴んで動かし、ダブルクリックで真ん中に戻る。**
			接続管理の仕切りと同じ作りです（`$lib/splitter.svelte`）。
			WAI-ARIA の「window splitter」は焦点を当てられる separator がそのまま定義なので、
			lint をここだけ黙らせます。**キーボードで動かせる状態を保つこと。**
		-->
		<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
		<!-- svelte-ignore a11y_no_noninteractive_tabindex -->
		<div
			class="pane-splitter"
			class:dragging={draggingPanes}
			role="separator"
			aria-orientation="vertical"
			aria-label={i18n.t('files.splitter')}
			aria-valuenow={Math.round(paneRatio * 100)}
			aria-valuemin={Math.round(MIN_PANE_RATIO * 100)}
			aria-valuemax={Math.round((1 - MIN_PANE_RATIO) * 100)}
			tabindex="0"
			onpointerdown={startPaneDrag}
			onpointermove={onPaneDrag}
			onpointerup={endPaneDrag}
			onpointercancel={endPaneDrag}
			ondblclick={resetRatio}
			onkeydown={onPaneSplitterKey}
		></div>

		<!-- サーバー -->
		<div
			class="pane shell"
			data-side="remote"
			role="group"
			aria-label={i18n.t('files.remote')}
			onpointerdown={(event) => onSideButton(event, 'remote')}
		>
			<div class="core">
				<header>
					<Icon name="server" />
					<button
						type="button"
						class="ghost nav"
						onclick={remoteBack}
						disabled={!connected || !canBack(remoteHist)}
						aria-label={i18n.t('files.back')}
						title={i18n.t('files.back')}
					>‹</button>
					<button
						type="button"
						class="ghost nav"
						onclick={remoteForward}
						disabled={!connected || !canForward(remoteHist)}
						aria-label={i18n.t('files.forward')}
						title={i18n.t('files.forward')}
					>›</button>
					<button
						type="button"
						class="ghost"
						onclick={goUp}
						disabled={!connected}
						aria-label={i18n.t('files.up')}
						title={i18n.t('files.up')}
					>
						<Icon name="arrow-up" size={13} />
					</button>
					<input
						class="path"
						bind:value={remoteDraft}
						onkeydown={(event) => {
							// **変換を確定する Enter では動かない。**打ちかけの場所を読みに行かない。
							if (isComposingKey(event)) return;
							if (event.key === 'Enter') void refresh(remoteDraft);
						}}
						disabled={!connected}
						aria-label={i18n.t('files.remote')}
						spellcheck="false"
					/>
					<button
						type="button"
						class="ghost"
						onclick={() => refresh(remoteDraft)}
						disabled={!connected || loading}
						aria-label={i18n.t('files.refresh')}
						title={i18n.t('files.refresh')}
					>
						<Icon name="refresh" size={13} />
					</button>
				</header>

				{#if !connected}
					<p class="empty">{i18n.t('files.notconnected')}</p>
				{:else if entries.length === 0}
					<p class="empty">{loading ? i18n.t('files.loading') : i18n.t('files.emptydir')}</p>
				{:else}
					<ul class="list">
						{#each entries as entry (entry.name)}
							<li
								class:picked={!entry.isDir && pickedRemote.includes(entry.name)}
								data-remote-entry={entry.name}
								data-secret
							>
								<Icon name={entry.isDir ? 'folder' : 'file'} size={12} />
								{#if entry.isDir}
									<button type="button" class="link" onclick={() => enter(entry.name)}>
										{entry.name}
									</button>
								{:else}
									<!-- **左と同じ操作にする。**押すと選び、選んだものが手元へ落ちる。 -->
									<button type="button" class="link plain" onclick={() => toggleRemote(entry.name)}>
										{entry.name}
									</button>
								{/if}
								<span class="size">{entry.isDir ? '' : humanSize(entry.size)}</span>
								<!--
									**AI が書けるか、行ごとに**（UI 案・2026-10-21／D22）。

									案は柵の中を橙で囲み、外に鍵の印と「読むだけ」を付けました。
									**判定は Rust の `WriteScope` が唯一の出どころ**で、
									ここで同じ規則を書き直しません —— ずれると**嘘の安心**になります。

									**人は制限されません。**この印は AI にだけかかるので、
									読み上げにもそう書きます（`files.scope.help`）。
								-->
								<span
									class="ai-write"
									class:open={entry.aiWritable === true}
									title={i18n.t('files.scope.help')}
								>
									{#if entry.aiWritable === true}
										{i18n.t('files.writable')}
									{:else}
										<Icon name="lock" size={10} />
										{i18n.t('files.readonly')}
									{/if}
								</span>
								{#if !entry.isDir && pickedRemote.includes(entry.name)}
									<span class="chosen-mark"><Icon name="check" size={11} /></span>
								{/if}
							</li>
						{/each}
					</ul>
				{/if}

				<footer class="stack">
					<!-- **どこへ落ちるかを、落とすボタンの隣に出す**（上げる側と同じ）。 -->
					<div class="sending">
						<button
							type="button"
							class="primary"
							onclick={download}
							disabled={!connected || pickedRemote.length === 0 || loading}
						>
							<Icon name="download" />
							{i18n.t('files.download', { count: String(pickedRemote.length) })}
						</button>
						<span class="to" title={localPath} data-secret>
							<Icon name="arrow-down" size={11} />
							{localPath}
						</span>
					</div>
					{#if pickedRemote.length === 1}
						<!-- **1 つ選んだときだけ**、名前を変える・消す（Phase 2）。複数を一度に消す口は作らない。 -->
						<RemoteFileActions
							connection={listedOn}
							dir={remotePath}
							name={pickedRemote[0]}
							disabled={!connected || loading}
							ondone={afterRemoteChange}
							onfail={(text, detail) => (failure = { text, detail })}
						/>
					{/if}
					{#if pickedRemote.length > 0}
						<!-- **既定は上書きしない。**落とす側が壊すのは人の手元のファイル。 -->
						<label class="overwrite">
							<input type="checkbox" bind:checked={overwrite} />
							{i18n.t('files.overwrite')}
						</label>
					{/if}
					<div class="sending">
						<input
							bind:value={newDirName}
							onkeydown={(event) => {
								// **変換を確定する Enter では作らない**（打ちかけの名前のフォルダができる）。
								if (isComposingKey(event)) return;
								if (event.key === 'Enter') void makeDir();
							}}
							placeholder={i18n.t('files.newdir')}
							aria-label={i18n.t('files.newdir')}
							disabled={!connected}
							spellcheck="false"
						/>
						<button type="button" onclick={makeDir} disabled={!connected || !newDirName.trim()}>
							<Icon name="folder" />
							{i18n.t('files.mkdir')}
						</button>
					</div>
				</footer>
			</div>
		</div>
	</div>

	<!-- **転送の列。**上げる・落とすを押したものがここに並びます（何も無ければ場所を取りません）。 -->
	<TransferQueue onsettled={onTransferSettled} />
</section>

{#if notice}
	<Toast text={notice} onDone={() => (notice = null)} />
{/if}

<!--
	**パスフレーズは正面から聞く**（Issue #7 の提案 2）。
	バーの中の小さな入力欄では、**［接続］を押して失敗するまで存在せず**、
	接続タブから押した人には見えませんでした。
	**保存しない方針は変えていません**（D11）。聞き方だけです。
-->
<style>
	/* 色は tokens.css の変数だけ。**ここに 16 進数を書かない。** */
	.files {
		display: flex;
		flex-direction: column;
		gap: 0.5rem;
		min-height: 0;
		flex: 1 1 auto;
	}

	/* 放り込める最中だけ、受け皿であることを見せる。 */
	.files.dropping .panes {
		outline: 1.5px dashed var(--accent);
		outline-offset: 3px;
		border-radius: var(--r-shell);
	}

	/* 二重縁。外の受け皿と、中身の面（DESIGN.md）。 */
	.shell {
		background: var(--shell-bg);
		border-radius: var(--r-shell);
		padding: var(--shell-pad);
		min-height: 0;
		box-shadow: var(--shell-ring);
	}

	.core {
		background: var(--surface);
		border-radius: var(--r-core);
		box-shadow: var(--lift-core);
		min-height: 0;
	}

	.bar .core {
		display: flex;
		align-items: center;
		gap: 10px;
		padding: 10px 14px;
		/* 英語の 1100px では「別の接続を開く」が右端で切れた。折り返して縦に伸ばす方がまし。 */
		flex-wrap: wrap;
		overflow: visible;
	}

	/* 開いている接続のタブ。**1 本残らずここに出る**（D25）。 */
	.conn-tabs {
		display: flex;
		align-items: center;
		gap: 0.25rem;
		/*
		 * **伸びません。**空いた幅は右隣の説明（`.scope`）が取ります ——
		 * タブが伸びても中身は増えないので、取っても使えません。
		 */
		flex: 0 1 auto;
		/*
		 * **1 枚分より狭くは縮みません**（Issue #34・2026-10-03）。
		 *
		 * `min-width: 0` だったので、右隣の説明文に押されて
		 * **1 本しか開いていなくても枠が中身より狭くなり**、
		 * 横スクロールバーが出て**右端のアイコンが切れて**いました ——
		 *
		 * > 接続は 1 本しか開いていないのに、スクロールしないと全体が見えない
		 *
		 * `min-content` は「いちばん広い 1 枚ぶん」です。**1 本なら出ません。**
		 * **3 本あってはみ出すときだけ**、そこまで縮んで横スクロールになります
		 * （報告の期待どおり）。
		 */
		min-width: min-content;
		overflow-x: auto;
		/* 横にだけ巻き取る帯。縦は 1 行のまま（書かないと縦も巻き取る箱になる）。 */
		overflow-y: hidden;
		/* **出るときは細く。**太い帯が枠の下に居座ると、1 行ぶん損します。 */
		scrollbar-width: thin;
	}

	.conn-tab {
		display: inline-flex;
		align-items: center;
		flex: none;
		/*
		 * **幅を中身そのものにする**（2026-09-18）。
		 *
		 * `flex: none` だけでは、**アプリの中では縮みました。**
		 * 画面は WebKit で、Chrome と flex の縮み方が違います ——
		 * 同じ CSS ファイルを Chrome で読ませると 1 件も詰まりません。
		 * **「規則は正しいのに、出るものが違う」**という形だったので、
		 * 規則に頼らず**幅そのものを中身に固定**します。
		 *
		 * 並びは横スクロールする作りなので、はみ出して困りません。
		 */
		width: max-content;
		/*
		 * **下限も明示する。**`flex: none` も `width` も、
		 * **アプリの中（WebKit）では効きませんでした。**
		 * 縮められない床をここで置きます。
		 */
		min-width: max-content;
		border-radius: var(--r-pill);
		border: 0;
		background: var(--shell-bg);
		box-shadow: var(--shell-ring);
		height: 32px;
	}

	.conn-tab.active {
		background: var(--surface-2);
		/* **印の色で示す。**どれが本番かをタブで見分けられるように。 */
		box-shadow: inset 0 0 0 1.5px var(--mark, var(--accent));
	}

	/*
	 * **`<button>` に flex を載せない**（2026-09-18・実機で切り分けました）。
	 *
	 * 載せていたとき、**名前の箱だけが中身より狭く決まり**、
	 * `Batch ru…` と詰められていました。外側（タブ・ボタン）は十分広く、
	 * **名前の箱だけが狭い** —— 色を付けて撮って、そう見えました。
	 * `width: 300px` を当てると名前は全部出たので、**文字ではなく箱**でした。
	 *
	 * WebKit は `<button>` の中身を無名ブロックで包むため、
	 * **中身基準の幅（`max-content`）が正しく出ません。**
	 * Chrome で同じ CSS を読ませると 1 件も詰まりません ——
	 * **規則は正しいのに、出るものが違う**という形でした。
	 *
	 * なので **flex をやめます。**隙間は余白で取り、名前は詰めません。
	 * 長い名前は**行ごと横へ流れます**（`.conn-tabs` が横スクロールします）。
	 * **詰めるより、流す方が読めます。**
	 */
	.conn-tab .tag {
		margin-left: 0.3rem;
	}

	.conn-tab button {
		border: none;
		background: none;
		border-radius: var(--r-pill);
		/*
		 * **名前を折り返さない**（2026-09-18 に実機で踏みました）。
		 *
		 * 名前に空白が入ると 2 行になり、**2 行目が切れて**出ていました
		 * （`Batch` の下に `(demo)` の頭だけが覗く）。
		 * **実際の接続名は 1 語が多いので、いままで出ていません。**
		 *
		 * 長い名前は**伸ばさずに詰める。**行が伸びると、
		 * 右の「AI が書けるのは」が押し出されて読めなくなります。
		 */
		white-space: nowrap;
	}

	.conn-tab .close {
		display: inline-flex;
		align-items: center;
		gap: 0.2rem;
		/* 字が付いて「押す釦」になったので、押せる大きさ（WCAG 2.2 の 24px）を持たせる */
		min-height: 24px;
		padding: 0.18rem 0.4rem 0.18rem 0.1rem;
		/* 字で出すので、薄すぎない色に（見つけられることが目的） */
		color: var(--fg-muted);
		white-space: nowrap;
	}

	.conn-tab .close-label {
		font-size: var(--text-xs);
	}

	.conn-tab .close:hover {
		color: var(--danger);
	}

	.add {
		flex: none;
		color: var(--fg-muted);
		/* **2 行に折らない**（英語では `Open another connection` で折れていました）。 */
		white-space: nowrap;
		/*
		 * **押せる大きさ（WCAG 2.2 の 24px）を、字の高さに任せない。**高さを書かないと
		 * 「字の高さ＋余白」になり、行の低い書体（Linux の DejaVu Sans）では 23px でした。
		 */
		min-height: 24px;
	}


	.tag {
		font-size: var(--text-xs);
		padding: 2px 7px;
		border-radius: var(--r-pill);
		border: 0;
		color: var(--fg-muted);
		font-weight: 700;
		background: color-mix(in srgb, currentColor 12%, transparent);
	}


	.scope,
	.hint {
		font-size: var(--text-sm);
		color: var(--fg-muted);
		white-space: nowrap;
		overflow: hidden;
		text-overflow: ellipsis;
		min-width: 0;
		flex: 1 1 auto;
	}


	.panes {
		display: grid;
		/* **取り分は割合で持つ。**ピクセルで持つと、窓を広げたとき片側だけが伸びる。 */
		grid-template-columns: calc(var(--pane-ratio, 0.5) * 100%) auto minmax(0, 1fr);
		/* `minmax(0, …)`：字が大きいと、右の面が中身の幅より狭まれず窓の外へ押し出していた（200%・2026-12-22）。 */
		gap: 0.5rem;
		min-height: 0;
		flex: 1 1 auto;
	}

	/* 窓が狭いときは上下に積む。**横に潰して両方読めなくしない。** */
	@media (max-width: 720px) {
		.panes {
			grid-template-columns: 1fr;
		}

		/* 積んだら左右の仕切りは意味を失う。**残すと掴めない棒が挟まる。** */
		.pane-splitter {
			display: none;
		}
	}

	.staging {
		display: flex;
		align-items: center;
		gap: 0.5rem;
		flex-wrap: wrap;
	}

	.staging .hint {
		font-size: var(--text-sm);
		color: var(--fg-muted);
	}

	/*
	 * **中身より小さくならないこと。**
	 *
	 * `.shell` は `min-height: 0` を持っており、**縮んでも中身を隠しません。**
	 * 縦の flex で場所が足りなくなると、はみ出した中身が
	 * 下の要素の上に重なって出ます（**接続ボタンとこの行が実際に重なりました**）。
	 * 縮んでよいのは、中で巻き取れるファイル一覧（`.panes`）だけです。
	 */
	/*
	 * **`.bar` はここだけ。**`display: flex` を足さないこと。
	 *
	 * 2026-09-18、`.sync` の重複をまとめたときに**この並びへ巻き込み**、
	 * `.bar` まで flex 容器になりました。すると中の芯（白）が
	 * **中身の幅しか取らなくなり、右に外殻の灰色が 291px 出ました。**
	 *
	 * 運用者の指摘は最初からここでした ——「**背景のグレーとズレているでしょ**」。
	 * **私は文字の詰まりばかり見ていて、形が揃っていないことを見ていませんでした。**
	 * 画素を読んで初めて数字になりました（y=90 で白が x=792 で切れ、以降が灰）。
	 */
	.bar {
		flex: 0 0 auto;
	}

	.sync {
		flex: 0 0 auto;
		display: flex;
		align-items: center;
		gap: 0.4rem;
		font-size: var(--text-control);
		padding: 0 0.1rem 0.35rem;
		/*
		 * **札を 2 行に折らない**（英語の画面で踏みました）。
		 * `Move both sides together` が折れて、行が押し広がっていました。
		 * 説明（`.hint`）の方は、もともと詰めて「…」で切る作りです。
		 */
		white-space: nowrap;
	}

	.sync .hint {
		color: var(--fg-muted);
		font-size: var(--text-sm);
	}

	/* 戻る／進む。**細い記号なので、当たり判定は文字より広く。** */
	.nav {
		min-width: 22px;
		font-size: 1rem;
		line-height: 1;
	}

	.pane-splitter {
		width: 8px;
		margin: 0 -0.25rem;
		cursor: col-resize;
		border-radius: var(--r-pill);
		background: transparent;
		position: relative;
		align-self: stretch;
	}

	/* **掴む所は広く、見える線は細く。**細い線を狙わせると外す。 */
	.pane-splitter::after {
		content: '';
		position: absolute;
		inset-block: 0;
		left: 50%;
		width: 2px;
		transform: translateX(-50%);
		border-radius: var(--r-pill);
		background: var(--hairline-strong);
	}

	.pane-splitter:hover::after,
	.pane-splitter:focus-visible::after,
	.pane-splitter.dragging::after {
		background: var(--accent);
	}

	.pane-splitter:focus-visible {
		outline: 2px solid var(--accent);
		outline-offset: 2px;
	}

	.pane {
		display: flex;
		min-height: 0;
	}

	.pane .core {
		display: flex;
		flex-direction: column;
		flex: 1 1 auto;
		min-height: 0;
		/* **入りきらないときは、面ごと巻き取る。**字を 200% にした 860×600 では上の帯が窓の半分近くを取り、一覧が高さ 0 に潰れて 1 行も見えず押せなかった（2026-12-24）。
		   普段は一覧（.list）が自分の中で巻き取るので、ここは動かない。 */
		overflow-x: hidden;
		overflow-y: auto;
	}

	.pane header,
	.pane footer {
		display: flex;
		align-items: center;
		gap: 8px;
		padding: 10px 14px 12px;
		flex: none;
	}

	.pane header {
		/* 字が大きい（200%）と、釦と場所の欄が 1 行に収まらない。折り返して窓の中に留める。 */
		flex-wrap: wrap;
	}

	.pane footer {
		padding: 10px 14px 12px;
	}

	.path {
		flex: 1 1 auto;
		min-width: 0;
		flex-basis: 8rem;
		font-family: var(--font-mono);
		font-size: var(--text-sm);
	}

	.list {
		list-style: none;
		margin: 0;
		padding: 0.2rem 0;
		overflow: auto;
		flex: 1 1 auto;
		/* 数行ぶんより低くしない（潰れると何も選べない）。足りなければ面が巻き取る。 */
		min-height: 6rem;
	}

	.list li {
		display: flex;
		align-items: center;
		gap: 8px;
		padding: 7px 8px;
		font-size: var(--text-control);
		/* **左寄せ。**中央寄せにすると一覧として読めない。 */
		text-align: left;
		margin: 0 6px;
		border-radius: 8px;
	}

	.list li:hover {
		background: var(--surface-2);
	}

	.size {
		font-family: var(--font-mono);
		font-size: var(--text-xs);
		color: var(--fg-faint);
		font-variant-numeric: tabular-nums;
		flex: none;
		/*
		 * **`18 B` を縦に折らない**（2026-09-18・英語の画面で踏みました）。
		 * 日本語では「18 B」が入る幅でも、**英語は語が長いので押し出されて**
		 * 数字と単位が別の行になっていました。**数字が読めない表は表ではありません。**
		 */
		white-space: nowrap;
	}

	/* 選んだファイル。**色だけに頼らない。**右端に印も出す。 */
	.list li.picked {
		background: var(--accent-soft);
	}

	.chosen-mark {
		flex: none;
		color: var(--accent);
		display: inline-flex;
	}

	/* 送り先。**送るボタンの隣に出す。**「どこからどこへ」が見えないと動けない。 */
	footer.stack {
		flex-direction: column;
		align-items: stretch;
		gap: 0.25rem;
	}

	.sending {
		display: flex;
		align-items: center;
		gap: 0.4rem;
		min-width: 0;
		/* 字が大きい（200%）と「作る」が窓の外へ押し出される。折り返して窓の中に留める。 */
		flex-wrap: wrap;
	}

	.sending > input {
		flex: 1 1 8rem;
		min-width: 0;
	}

	.to {
		display: inline-flex;
		align-items: center;
		gap: 0.2rem;
		font-family: var(--font-mono);
		font-size: var(--text-xs);
		color: var(--fg-muted);
		white-space: nowrap;
		overflow: hidden;
		text-overflow: ellipsis;
		min-width: 0;
	}

	/* 上書きの許し。**押すたびに戻る**ので、見えていないと気づけない。 */
	/*
	 * **AI が書けるかの印**（UI 案・2026-10-21／D22）。
	 *
	 * 書ける所は**橙**（AI の色）で囲みます ——
	 * 「これは AI にかかっている囲い」が色で読める。
	 * 読むだけの所は**鍵の印と文字**で、色では主張しません ——
	 * **既定は全部読むだけ**なので、そこを警告色にすると画面が真っ赤になります。
	 *
	 * **色だけに頼りません。**どちらも文字が入っています。
	 */
	.ai-write {
		display: inline-flex;
		align-items: center;
		gap: 0.2rem;
		flex: none;
		font-size: var(--text-xs);
		line-height: 1;
		padding: 0.14rem 0.4rem;
		border-radius: var(--r-pill);
		border: 0;
		color: var(--fg-dim);
		white-space: nowrap;
		box-shadow: inset 0 0 0 1px var(--hairline);
	}

	.ai-write.open {
		border-color: var(--ai);
		background: var(--ai-soft);
		color: var(--warning);
		font-weight: 700;
	}

	.overwrite {
		display: inline-flex;
		align-items: center;
		gap: 0.3rem;
		font-size: var(--text-sm);
		color: var(--fg-muted);
		cursor: pointer;
	}

	.overwrite input {
		width: auto;
		margin: 0;
		accent-color: var(--accent);
	}

	button.tiny {
		font-size: var(--text-xs);
		align-self: flex-start;
		color: var(--fg-muted);
		/* **押せる大きさは 24px から**（WCAG 2.2・見栄えの検め 2026-10-26）。21px だった。 */
		min-height: 24px;
	}

	/* ディレクトリは移動、ファイルは選択。**見た目で区別する。** */
	.link.plain {
		color: inherit;
	}

	.link {
		background: none;
		border: none;
		padding: 0;
		font: inherit;
		color: var(--accent);
		cursor: pointer;
		flex: 1 1 auto;
		min-width: 0;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
		text-align: left;
		height: auto;
		box-shadow: none;
		border-radius: 0;
		font-size: var(--text-control);
	}

	.empty {
		margin: 0;
		padding: 1.2rem 0.8rem;
		font-size: var(--text-sm);
		color: var(--fg-faint);
		flex: 1 1 auto;
	}

	button {
		display: inline-flex;
		align-items: center;
		gap: 0.35rem;
		font: inherit;
		font-size: var(--text-control);
		padding: 0 12px;
		border-radius: var(--r-pill);
		border: 0;
		background: var(--shell-bg);
		color: var(--fg);
		cursor: pointer;
		flex: none;
		transition: background var(--fast) var(--ease); /* 動きを減らす設定で 0 になる */
		height: var(--control-h);
		box-shadow: inset 0 0 0 1px var(--hairline-strong);
		white-space: nowrap;
	}

	/*
	 * **`.primary` を巻き込まないこと。**
	 *
	 * `button:hover:not(:disabled)` は `button.primary` より詳細度が高く、
	 * ホバーすると地だけが暗い面に置き換わり、**文字色は濃いまま**残ります。
	 * 暗いテーマでは `#06251C` の字が `#1C222A` の地に乗り、
	 * **ほぼ黒同士で読めなくなっていました**（実機で指摘・2026-09-03）。
	 */
	button:hover:not(:disabled):not(.primary) {
		background: var(--surface-2);
	}

	/* 主ボタンは**同じ色相のまま**明るくする。地と文字の関係を崩さない。 */
	button.primary:hover:not(:disabled) {
		filter: brightness(1.08);
	}

	button:disabled {
		opacity: 0.45;
		cursor: default;
	}

	button.primary {
		background: var(--selected);
		color: var(--selected-fg);
		box-shadow: none;
		font-weight: 700;
		height: 32px;
		padding: 0 14px;
	}

	button.ghost {
		background: none;
		padding: 4px;
		box-shadow: none;
		height: auto;
	}

	/*
	 * **字を打つ欄だけ。**チェックボックスにまで高さ 32px が当たり、
	 * 「左右を連れて歩く」の左に上下へはみ出す細い枠が出ていました（#28・0.1.31 の実機）。
	 */
	input:not([type='checkbox']):not([type='radio']) {
		font: inherit;
		font-size: var(--text-sm);
		padding: 0 10px;
		border-radius: var(--r-control);
		border: 0;
		background: var(--surface-input);
		color: var(--fg);
		height: 32px;
		box-sizing: border-box;
		box-shadow: inset 0 0 0 1px var(--hairline-strong);
	}
	input:not([type='checkbox']):not([type='radio']):focus {
		/* 透明の輪を残す。普段は見えず、ハイコントラスト（強制色）では OS の色で描かれる（影は強制色で消える）。 */
		outline: 2px solid transparent;
		box-shadow:
			inset 0 0 0 1px var(--accent),
			0 0 0 3px var(--accent-soft);
	}
</style>
