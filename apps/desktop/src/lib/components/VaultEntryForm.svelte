<script lang="ts">
	/**
	 * **項目を足す・直す欄。**
	 *
	 * - 直すとき、パスワードの欄は**空で始まります**（前のパスワードは画面へ持ってきません）。
	 *   空のまま保存すれば、前のままです。
	 * - ［生成］は OS の乱数で作ります。作ったものは見えるようにします
	 *   （見えないまま保存して、何が入ったか分からない、を作らない）。
	 */
	import { invoke } from '@tauri-apps/api/core';
	import { untrack } from 'svelte';

	import { i18n } from '$lib/i18n/i18n.svelte';
	import { generatePassword } from '$lib/vault/password-gen';
	import type { EntryInput, LoginEntry } from '$lib/vault/vault';

	import Icon from './Icon.svelte';

	let {
		entry,
		onsaved,
		oncancel,
		onfail
	}: {
		/** 直す項目。足すときは `null`。 */
		entry: LoginEntry | null;
		onsaved: () => void;
		oncancel: () => void;
		onfail: (error: unknown) => void;
	} = $props();

	// 開いたときの値で始める（途中で親が一覧を読み直しても、打ちかけを上書きしない）。
	const initial = untrack(() => entry);
	let title = $state(initial?.title ?? '');
	let username = $state(initial?.username ?? '');
	let url = $state(initial?.url ?? '');
	let note = $state(initial?.note ?? '');
	let password = $state('');
	let isPasswordShown = $state(false);
	let problem = $state<string | null>(null);
	let busy = $state(false);

	function generate() {
		password = generatePassword();
		isPasswordShown = true;
	}

	async function save(event: SubmitEvent) {
		event.preventDefault();
		problem = null;
		if (title.trim() === '') {
			problem = i18n.t('vault.need.title');
			return;
		}
		if (initial === null && password === '') {
			problem = i18n.t('vault.need.password');
			return;
		}
		const input: EntryInput = { title: title.trim(), username, url, note };
		busy = true;
		try {
			if (initial === null) {
				await invoke('vault_add', { entry: input, password });
			} else {
				await invoke('vault_update', {
					id: initial.id,
					entry: input,
					password: password === '' ? null : password
				});
			}
			password = '';
			onsaved();
		} catch (error: unknown) {
			onfail(error);
		} finally {
			busy = false;
		}
	}
</script>

<form class="vault-card vault-wide" onsubmit={save}>
	<h2>{initial === null ? i18n.t('vault.new.title') : i18n.t('vault.edit.title')}</h2>

	<label>
		<span>{i18n.t('vault.field.title')}</span>
		<input bind:value={title} autocomplete="off" spellcheck="false" />
	</label>
	<label>
		<span>{i18n.t('vault.field.username')}</span>
		<input bind:value={username} autocomplete="off" spellcheck="false" autocapitalize="off" />
	</label>
	<label>
		<span>{i18n.t('vault.field.url')}</span>
		<input bind:value={url} autocomplete="off" spellcheck="false" autocapitalize="off" />
	</label>
	<label>
		<span>{i18n.t('vault.field.password')}</span>
		<span class="vault-password-row">
			<input
				type={isPasswordShown ? 'text' : 'password'}
				bind:value={password}
				aria-label={i18n.t('vault.field.password')}
				placeholder={initial === null ? '' : i18n.t('vault.field.password.keep')}
				autocomplete="off"
				spellcheck="false"
				autocapitalize="off"
			/>
			<button
				type="button"
				aria-pressed={isPasswordShown}
				onclick={() => (isPasswordShown = !isPasswordShown)}
			>
				<Icon name={isPasswordShown ? 'eye-off' : 'eye'} size={13} />
				{isPasswordShown ? i18n.t('vault.hide') : i18n.t('vault.show')}
			</button>
			<button type="button" onclick={generate}>{i18n.t('vault.generate')}</button>
		</span>
	</label>
	<label>
		<span>{i18n.t('vault.field.note')}</span>
		<textarea bind:value={note} rows="3" spellcheck="false"></textarea>
	</label>

	{#if problem}<p class="vault-failure" role="alert">{problem}</p>{/if}
	<div class="vault-actions">
		<button type="button" onclick={oncancel}>{i18n.t('vault.cancel')}</button>
		<button type="submit" class="vault-primary" disabled={busy}>{i18n.t('vault.save')}</button>
	</div>
</form>
