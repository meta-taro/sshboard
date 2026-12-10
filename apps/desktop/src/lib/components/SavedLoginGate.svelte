<script lang="ts">
	/**
	 * **「保存したパスワードを使ってよいか」の問いを、実行体から受けて窓に出す。**
	 *
	 * 問いは実行体が持っています（待っている AI の呼びが戻ると、問いも消えます）。
	 * ここは、それを受け取り、入れ物の状態（開いているか）を読み、人の答えを返すだけです。
	 * 見た目は `SavedLoginDialog` にあります。
	 */
	import { invoke } from '@tauri-apps/api/core';
	import { listen } from '@tauri-apps/api/event';
	import { onMount } from 'svelte';

	import { i18n } from '$lib/i18n/i18n.svelte';
	import { failureText, isLockedFailure, type VaultStatus } from '$lib/vault/vault';

	import SavedLoginDialog, { type SavedLoginAsk } from './SavedLoginDialog.svelte';

	interface Props {
		/** 接続の識別子から、人が付けた名前を引く。 */
		nameOf: (connection: string) => string | undefined;
	}
	let { nameOf }: Props = $props();

	let ask = $state<SavedLoginAsk | null>(null);
	let status = $state<VaultStatus | null>(null);
	let failure = $state<string | null>(null);
	let busy = $state(false);

	async function readStatus(): Promise<void> {
		try {
			status = await invoke<VaultStatus>('vault_status');
		} catch {
			// 読めなくても窓は出す。押したときに、実行体が開いているかを確かめます。
			status = null;
		}
	}

	function show(asked: SavedLoginAsk | null): void {
		ask = asked;
		failure = null;
		busy = false;
		if (asked) void readStatus();
	}

	async function answer(allow: boolean): Promise<void> {
		if (busy) return;
		busy = true;
		failure = null;
		try {
			await invoke('saved_login_answer', { allow });
			// 問いは、実行体からの知らせで下ります。
		} catch (error: unknown) {
			// **閉じていたら、解錠の欄を出す**（問いは残っています）。
			if (isLockedFailure(error)) await readStatus();
			failure = failureText(error, (key, vars) => i18n.t(key, vars));
		} finally {
			busy = false;
		}
	}

	onMount(() => {
		const stops: Array<() => void> = [];
		// **起動直後の取りこぼしも拾う。**購読だけだと、前に出た問いが出ません。
		invoke<SavedLoginAsk | null>('saved_login_request')
			.then((asked) => show(asked ?? null))
			.catch(() => {
				/* 取れなくても画面は出す */
			});
		listen<SavedLoginAsk | null>('saved-login://request', (event) => show(event.payload))
			.then((stop) => stops.push(stop))
			.catch(() => {
				/* 購読できないだけ。画面は出す。 */
			});
		return () => stops.forEach((stop) => stop());
	});
</script>

{#if ask}
	<SavedLoginDialog
		{ask}
		connectionName={nameOf(ask.connection)}
		{status}
		{failure}
		{busy}
		onUse={() => void answer(true)}
		onDeny={() => void answer(false)}
		onUnlocked={() => {
			failure = null;
			void readStatus();
		}}
		onUnlockFail={(error) => {
			failure = failureText(error, (key, vars) => i18n.t(key, vars));
		}}
	/>
{/if}
