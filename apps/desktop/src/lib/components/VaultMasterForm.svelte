<script lang="ts">
	/**
	 * **マスターパスワードを置く・変える欄**（最初の設定と、解錠の設定の両方で使います）。
	 *
	 * 2 回打たせます —— 打ち間違えたまま置くと、人が自分を締め出すためです。
	 * 置かれるのはハッシュだけで、忘れたら取り戻せないことを、欄のそばに書きます。
	 */
	import { invoke } from '@tauri-apps/api/core';

	import { i18n } from '$lib/i18n/i18n.svelte';

	let {
		needsCurrent,
		ondone,
		onfail
	}: {
		/** すでに置いてあるか（あれば、いまのものを聞きます）。 */
		needsCurrent: boolean;
		ondone: () => void;
		onfail: (error: unknown) => void;
	} = $props();

	let current = $state('');
	let fresh = $state('');
	let again = $state('');
	let problem = $state<string | null>(null);
	let busy = $state(false);

	async function save(event: SubmitEvent) {
		event.preventDefault();
		problem = null;
		if (fresh === '') {
			problem = i18n.t('vault.master.empty');
			return;
		}
		if (fresh !== again) {
			problem = i18n.t('vault.master.mismatch');
			return;
		}
		busy = true;
		try {
			await invoke('vault_set_master_password', {
				current: needsCurrent ? current : null,
				newPassword: fresh
			});
			current = '';
			fresh = '';
			again = '';
			ondone();
		} catch (error: unknown) {
			onfail(error);
		} finally {
			busy = false;
		}
	}
</script>

<form class="vault-sub" onsubmit={save}>
	{#if needsCurrent}
		<label>
			<span>{i18n.t('vault.master.current')}</span>
			<input type="password" bind:value={current} autocomplete="off" spellcheck="false" />
		</label>
	{/if}
	<label>
		<span>{i18n.t('vault.master.new')}</span>
		<input type="password" bind:value={fresh} autocomplete="off" spellcheck="false" />
	</label>
	<label>
		<span>{i18n.t('vault.master.again')}</span>
		<input type="password" bind:value={again} autocomplete="off" spellcheck="false" />
	</label>
	<p class="vault-dim">{i18n.t('vault.master.what')}</p>
	{#if problem}<p class="vault-failure" role="alert">{problem}</p>{/if}
	<div class="vault-actions">
		<button type="submit" class="vault-primary" disabled={busy}>
			{needsCurrent ? i18n.t('vault.master.change') : i18n.t('vault.master.set')}
		</button>
	</div>
</form>
