<script lang="ts">
	/**
	 * **入口**（閉じているとき）。**人が選んだ手段の欄だけ**を出します。
	 *
	 * 選んでいない手段の欄を出すと、人は「これも要るのか」と迷い、
	 * 要らないものを打ちます。生体認証は欄ではなく、押したあとに OS の窓が出ます。
	 */
	import { invoke } from '@tauri-apps/api/core';

	import { i18n } from '$lib/i18n/i18n.svelte';
	import type { VaultStatus } from '$lib/vault/vault';

	import Icon from './Icon.svelte';

	let {
		status,
		onunlocked,
		onfail
	}: {
		status: VaultStatus;
		onunlocked: () => void;
		onfail: (error: unknown) => void;
	} = $props();

	let masterPassword = $state('');
	let totpCode = $state('');
	let waiting = $state(false);

	async function unlock(event: SubmitEvent) {
		event.preventDefault();
		if (waiting) return;
		waiting = true;
		try {
			await invoke('vault_unlock', {
				masterPassword: status.masterPassword ? masterPassword : null,
				totpCode: status.totp ? totpCode.trim() : null
			});
			onunlocked();
		} catch (error: unknown) {
			onfail(error);
		} finally {
			// **打ったものを残さない。**6 桁は 1 回きりで、パスワードは画面に置いておかない。
			masterPassword = '';
			totpCode = '';
			waiting = false;
		}
	}
</script>

<form class="vault-card" onsubmit={unlock}>
	<h2><Icon name="lock" size={15} />{i18n.t('vault.locked.title')}</h2>
	<p class="vault-dim">{i18n.t('vault.locked.what')}</p>

	{#if status.masterPassword}
		<label>
			<span>{i18n.t('vault.unlock.master')}</span>
			<input
				type="password"
				bind:value={masterPassword}
				autocomplete="off"
				spellcheck="false"
				required
			/>
		</label>
	{/if}
	{#if status.totp}
		<label>
			<span>{i18n.t('vault.unlock.code')}</span>
			<input
				class="vault-code"
				bind:value={totpCode}
				inputmode="numeric"
				autocomplete="off"
				maxlength="6"
				spellcheck="false"
				required
			/>
		</label>
	{/if}
	{#if status.biometric}
		<p class="vault-dim">{i18n.t('vault.unlock.biometric')}</p>
	{/if}

	<div class="vault-actions">
		<button type="submit" class="vault-primary" disabled={waiting}>
			{waiting ? i18n.t('vault.unlocking') : i18n.t('vault.unlock')}
		</button>
	</div>
</form>
