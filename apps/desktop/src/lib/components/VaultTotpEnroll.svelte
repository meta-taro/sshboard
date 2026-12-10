<script lang="ts">
	/**
	 * **認証アプリの登録**（QR を出し、写した先の 6 桁で確かめる）。
	 *
	 * 6 桁が合うまで、種は置かれません（写し損ねた種で、人が自分を締め出さないため）。
	 *
	 * **QR には種が写っています。**この面が出ているあいだ、撮影は面ごと伏せられます。
	 * QR の絵は実行体が作ったもので、外から来た文字は入っていません。
	 */
	import { invoke } from '@tauri-apps/api/core';
	import { onMount } from 'svelte';

	import { i18n } from '$lib/i18n/i18n.svelte';
	import type { TotpSetup } from '$lib/vault/vault';

	let { ondone, onfail }: { ondone: () => void; onfail: (error: unknown) => void } = $props();

	let setup = $state<TotpSetup | null>(null);
	let code = $state('');
	let busy = $state(false);

	onMount(() => {
		invoke<TotpSetup>('vault_totp_begin')
			.then((made) => (setup = made))
			.catch(onfail);
	});

	async function confirm(event: SubmitEvent) {
		event.preventDefault();
		busy = true;
		try {
			await invoke('vault_totp_confirm', { code: code.trim() });
			ondone();
		} catch (error: unknown) {
			onfail(error);
		} finally {
			code = '';
			busy = false;
		}
	}
</script>

{#if setup}
	<form class="vault-sub" onsubmit={confirm}>
		<p class="vault-dim">{i18n.t('vault.totp.scan', { label: setup.label })}</p>
		<!-- eslint-disable-next-line svelte/no-at-html-tags -->
		<div class="vault-qr">{@html setup.qrSvg}</div>
		<p class="vault-dim">{i18n.t('vault.totp.manual')}</p>
		<code class="vault-manual">{setup.manual}</code>
		<label>
			<span>{i18n.t('vault.totp.code')}</span>
			<input
				class="vault-code"
				bind:value={code}
				inputmode="numeric"
				autocomplete="off"
				maxlength="6"
				spellcheck="false"
				required
			/>
		</label>
		<div class="vault-actions">
			<button type="submit" class="vault-primary" disabled={busy}>
				{i18n.t('vault.totp.confirm')}
			</button>
		</div>
	</form>
{:else}
	<p class="vault-dim">{i18n.t('vault.loading')}</p>
{/if}
