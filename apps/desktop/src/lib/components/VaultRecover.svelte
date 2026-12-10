<script lang="ts">
	/**
	 * **一覧から消えた項目を探して戻す**（解錠の設定の面に置きます）。
	 *
	 * もう 1 つのアプリと同時に保存すると、項目が一覧から消えることがあります。
	 * 項目とパスワードは資格情報ストアに残っているので、探して一覧へ戻します。
	 *
	 * - **人が押したときだけ**探します。
	 * - **足すだけで、何も消しません。**読めない項目は数えるだけで、触りません。
	 */
	import { invoke } from '@tauri-apps/api/core';

	import { i18n } from '$lib/i18n/i18n.svelte';
	import type { RecoveredEntries } from '$lib/vault/vault';

	let {
		onchanged,
		onfail
	}: {
		onchanged: () => void;
		onfail: (error: unknown) => void;
	} = $props();

	let busy = $state(false);
	let found = $state<RecoveredEntries | null>(null);

	/** 結果の文。読めない項目があれば、触っていないことを続けて言います。 */
	const result = $derived.by(() => {
		if (found === null) return null;
		const main =
			found.titles.length > 0
				? i18n.t('vault.recover.found', {
						count: found.titles.length,
						titles: found.titles.join(', ')
					})
				: i18n.t('vault.recover.none');
		if (found.skipped === 0) return main;
		return `${main} ${i18n.t('vault.recover.skipped', { count: found.skipped })}`;
	});

	async function search() {
		busy = true;
		found = null;
		try {
			const recovered = await invoke<RecoveredEntries>('vault_recover_dropped');
			found = recovered;
			if (recovered.titles.length > 0) onchanged();
		} catch (error: unknown) {
			onfail(error);
		} finally {
			busy = false;
		}
	}
</script>

<div class="vault-factor" data-vault-recover>
	<div class="vault-factor-head">
		<strong>{i18n.t('vault.recover.title')}</strong>
		<span class="vault-factor-actions">
			<button type="button" onclick={search} disabled={busy}>
				{busy ? i18n.t('vault.recover.busy') : i18n.t('vault.recover')}
			</button>
		</span>
	</div>
	<p class="vault-dim">{i18n.t('vault.recover.what')}</p>
	{#if result}<p class="vault-notice" role="status">{result}</p>{/if}
</div>
