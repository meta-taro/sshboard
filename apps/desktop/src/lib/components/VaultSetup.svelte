<script lang="ts">
	/**
	 * **最初の設定**（解錠の手段が 1 つも無いとき）。少なくとも 1 つ選んでもらいます。
	 *
	 * **生体認証だけで始めることもできます**が、その前にはっきり注意を出します ——
	 * 読み取りが使えなくなると、開ける手段が無くなるためです。
	 * マスターパスワードも足すことを勧めますが、止めはしません。
	 */
	import { invoke } from '@tauri-apps/api/core';

	import { i18n } from '$lib/i18n/i18n.svelte';
	import { FACTOR_LABEL, type BiometricStatus, type FactorName } from '$lib/vault/vault';

	import VaultMasterForm from './VaultMasterForm.svelte';
	import VaultTotpEnroll from './VaultTotpEnroll.svelte';

	let {
		biometric,
		onchanged,
		onfail
	}: {
		biometric: BiometricStatus | null;
		onchanged: () => void;
		onfail: (error: unknown) => void;
	} = $props();

	const CHOICES: FactorName[] = ['masterPassword', 'totp', 'biometric'];

	let picked = $state<FactorName | null>(null);
	let busy = $state(false);

	async function startWithBiometricOnly() {
		busy = true;
		try {
			await invoke('vault_set_factor', { factor: 'biometric', enabled: true });
			onchanged();
		} catch (error: unknown) {
			onfail(error);
		} finally {
			busy = false;
		}
	}
</script>

<div class="vault-card">
	<h2>{i18n.t('vault.setup.title')}</h2>
	<p class="vault-dim">{i18n.t('vault.setup.what')}</p>

	<div class="vault-choices">
		{#each CHOICES as factor (factor)}
			<button
				type="button"
				class:active={picked === factor}
				aria-pressed={picked === factor}
				onclick={() => (picked = factor)}
			>
				{i18n.t(FACTOR_LABEL[factor])}
			</button>
		{/each}
	</div>

	{#if picked === 'masterPassword'}
		<VaultMasterForm needsCurrent={false} ondone={onchanged} {onfail} />
	{:else if picked === 'totp'}
		<VaultTotpEnroll ondone={onchanged} {onfail} />
	{:else if picked === 'biometric'}
		<div class="vault-sub">
			<p class="vault-warning" role="note">{i18n.t('vault.biometric.only.warn')}</p>
			<p class="vault-dim">{i18n.t('vault.biometric.what')}</p>
			{#if biometric && !biometric.available}
				<p class="vault-failure">
					{i18n.t('vault.biometric.unavailable', { detail: biometric.reason ?? '' })}
				</p>
			{/if}
			<div class="vault-actions">
				<button type="button" class="vault-primary" onclick={() => (picked = 'masterPassword')}>
					{i18n.t('vault.master.set')}
				</button>
				<button
					type="button"
					onclick={startWithBiometricOnly}
					disabled={busy || !biometric?.available}
				>
					{i18n.t('vault.biometric.only.start')}
				</button>
			</div>
		</div>
	{/if}
</div>
