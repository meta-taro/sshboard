<script lang="ts">
	/**
	 * **解錠の設定**（開いているときだけ出ます）。
	 *
	 * 手段は 3 つ —— マスターパスワード・認証アプリの 6 桁・生体認証。**選んだものは全部要ります。**
	 *
	 * - **最後の 1 つは外せません**（外すと、誰でも設定し直せる状態に戻るため）。
	 * - 外すのは守りを弱める操作なので、1 回確かめます（焦点は「外さない」側）。
	 * - **生体認証だけ**になっているあいだは、注意を出し続けます。
	 *
	 * いちばん下に、一覧から消えた項目を探す釦を置いています（`VaultRecover`）。
	 */
	import { invoke } from '@tauri-apps/api/core';

	import { i18n } from '$lib/i18n/i18n.svelte';
	import {
		FACTOR_LABEL,
		isBiometricOnly,
		type BiometricStatus,
		type FactorName,
		type VaultStatus
	} from '$lib/vault/vault';

	import ConfirmDialog from './ConfirmDialog.svelte';
	import VaultMasterForm from './VaultMasterForm.svelte';
	import VaultRecover from './VaultRecover.svelte';
	import VaultTotpEnroll from './VaultTotpEnroll.svelte';

	let {
		status,
		biometric,
		onchanged,
		onfail,
		onnote
	}: {
		status: VaultStatus;
		biometric: BiometricStatus | null;
		onchanged: () => void;
		onfail: (error: unknown) => void;
		onnote: (text: string) => void;
	} = $props();

	const FACTORS: FactorName[] = ['masterPassword', 'totp', 'biometric'];

	/** 開いている欄（マスターパスワードを打つ・QR を読む）。 */
	let open = $state<FactorName | null>(null);
	let removing = $state<FactorName | null>(null);
	let busy = $state(false);

	const inUse = $derived<Record<FactorName, boolean>>({
		masterPassword: status.masterPassword,
		totp: status.totp,
		biometric: status.biometric
	});
	const usedCount = $derived(FACTORS.filter((factor) => inUse[factor]).length);

	async function setFactor(factor: FactorName, enabled: boolean) {
		busy = true;
		try {
			await invoke('vault_set_factor', { factor, enabled });
			onnote(i18n.t('vault.saved'));
			onchanged();
		} catch (error: unknown) {
			onfail(error);
		} finally {
			busy = false;
		}
	}

	function done() {
		open = null;
		onnote(i18n.t('vault.saved'));
		onchanged();
	}

	function confirmRemove() {
		const factor = removing;
		removing = null;
		if (factor !== null) void setFactor(factor, false);
	}
</script>

<div class="vault-card vault-wide">
	<h2>{i18n.t('vault.settings')}</h2>
	<p class="vault-dim">{i18n.t('vault.settings.what')}</p>

	{#if isBiometricOnly(status)}
		<p class="vault-warning" role="note">{i18n.t('vault.biometric.only.warn')}</p>
	{/if}

	{#each FACTORS as factor (factor)}
		<div class="vault-factor" data-factor={factor}>
			<div class="vault-factor-head">
				<strong>{i18n.t(FACTOR_LABEL[factor])}</strong>
				<span class="vault-state" class:on={inUse[factor]}>
					{inUse[factor] ? i18n.t('vault.factor.on') : i18n.t('vault.factor.off')}
				</span>
				<span class="vault-factor-actions">
					{#if factor === 'masterPassword'}
						<button type="button" onclick={() => (open = open === factor ? null : factor)}>
							{status.masterPasswordStored
								? i18n.t('vault.master.change')
								: i18n.t('vault.master.set')}
						</button>
					{:else if factor === 'totp'}
						<button type="button" onclick={() => (open = open === factor ? null : factor)}>
							{status.totp ? i18n.t('vault.totp.again') : i18n.t('vault.totp.begin')}
						</button>
					{:else if !inUse[factor]}
						<button
							type="button"
							onclick={() => setFactor(factor, true)}
							disabled={busy || !biometric?.available}
						>
							{i18n.t('vault.factor.use')}
						</button>
					{/if}
					{#if inUse[factor]}
						<button
							type="button"
							class="vault-danger"
							onclick={() => (removing = factor)}
							disabled={busy || usedCount < 2}
							title={usedCount < 2 ? i18n.t('vault.error.lastFactor') : undefined}
						>
							{i18n.t('vault.factor.remove')}
						</button>
					{/if}
				</span>
			</div>

			{#if factor === 'biometric'}
				<p class="vault-dim">{i18n.t('vault.biometric.what')}</p>
				{#if biometric && !biometric.available}
					<p class="vault-dim">
						{i18n.t('vault.biometric.unavailable', { detail: biometric.reason ?? '' })}
					</p>
				{/if}
			{/if}
			{#if open === factor && factor === 'masterPassword'}
				<VaultMasterForm needsCurrent={status.masterPasswordStored} ondone={done} {onfail} />
			{:else if open === factor && factor === 'totp'}
				<VaultTotpEnroll ondone={done} {onfail} />
			{/if}
		</div>
	{/each}

	<VaultRecover {onchanged} {onfail} />
</div>

{#if removing}
	<ConfirmDialog
		title={i18n.t('vault.factor.remove.title')}
		body={i18n.t('vault.factor.remove.body', { factor: i18n.t(FACTOR_LABEL[removing]) })}
		yes={i18n.t('vault.factor.remove.yes')}
		no={i18n.t('vault.factor.remove.no')}
		onyes={confirmRemove}
		onno={() => (removing = null)}
	/>
{/if}
