<script lang="ts">
	/**
	 * **項目の一覧**（開いているとき）。
	 *
	 * - **パスワードは、一覧には来ていません。**写すときは実行体が直接クリップボードへ書き
	 *   （画面を通りません）、30 秒で消します。
	 * - 画面で見たいときだけ、その 1 件ぶんを取りに行きます。出ても伏せ字で、
	 *   ［表示］を押した人にだけ読め、**30 秒で隠れます。**
	 * - 消すのは取り消せないので、1 回確かめます（焦点は「消さない」側）。
	 */
	import { invoke } from '@tauri-apps/api/core';
	import { onDestroy } from 'svelte';

	import { i18n } from '$lib/i18n/i18n.svelte';
	import { matching, REVEAL_HIDE_MS, type LoginEntry } from '$lib/vault/vault';

	import ConfirmDialog from './ConfirmDialog.svelte';
	import Icon from './Icon.svelte';

	let {
		entries,
		onedit,
		onchanged,
		onfail,
		onnote
	}: {
		entries: readonly LoginEntry[];
		onedit: (entry: LoginEntry) => void;
		onchanged: (text: string | null) => void;
		onfail: (error: unknown) => void;
		onnote: (text: string) => void;
	} = $props();

	/** 伏せ字として出す丸の数。**本当の長さは出しません。** */
	const MASK = '••••••••••';

	let query = $state('');
	let deleting = $state<LoginEntry | null>(null);
	/** いま画面に出しているパスワード（1 件だけ）。 */
	let shown = $state<{ id: string; password: string } | null>(null);
	let hideTimer: ReturnType<typeof setTimeout> | undefined;

	const found = $derived(matching(entries, query));

	function hide() {
		if (hideTimer !== undefined) clearTimeout(hideTimer);
		hideTimer = undefined;
		shown = null;
	}

	async function toggleShow(entry: LoginEntry) {
		if (shown?.id === entry.id) {
			hide();
			return;
		}
		hide();
		try {
			const password = await invoke<string>('vault_reveal', { id: entry.id });
			shown = { id: entry.id, password };
			hideTimer = setTimeout(hide, REVEAL_HIDE_MS);
		} catch (error: unknown) {
			onfail(error);
		}
	}

	async function copyPassword(entry: LoginEntry) {
		try {
			const secs = await invoke<number>('vault_copy_password', { id: entry.id });
			onnote(i18n.t('vault.copied.password', { secs }));
		} catch (error: unknown) {
			onfail(error);
		}
	}

	async function copyUsername(entry: LoginEntry) {
		try {
			await navigator.clipboard.writeText(entry.username);
			onnote(i18n.t('vault.copied.username'));
		} catch (error: unknown) {
			onfail(error);
		}
	}

	async function remove() {
		const entry = deleting;
		deleting = null;
		if (entry === null) return;
		try {
			await invoke('vault_remove', { id: entry.id });
			if (shown?.id === entry.id) hide();
			onchanged(i18n.t('vault.deleted'));
		} catch (error: unknown) {
			onfail(error);
		}
	}

	onDestroy(hide);
</script>

<div class="vault-list-head">
	<input
		type="search"
		bind:value={query}
		placeholder={i18n.t('vault.search')}
		aria-label={i18n.t('vault.search')}
		autocomplete="off"
		spellcheck="false"
	/>
</div>

{#if entries.length === 0}
	<p class="vault-dim">{i18n.t('vault.empty')}</p>
{:else if found.length === 0}
	<p class="vault-dim">{i18n.t('vault.nomatch', { query: query.trim() })}</p>
{:else}
	<ul class="vault-list">
		{#each found as entry (entry.id)}
			<li data-entry={entry.id}>
				<div class="vault-entry-text">
					<strong class="vault-entry-title">{entry.title}</strong>
					{#if entry.username}<span class="vault-entry-user">{entry.username}</span>{/if}
					{#if entry.url}<span class="vault-entry-url">{entry.url}</span>{/if}
					<span class="vault-entry-password" class:revealed={shown?.id === entry.id}>
						{shown?.id === entry.id ? shown.password : MASK}
					</span>
				</div>
				<div class="vault-entry-actions">
					<button type="button" onclick={() => copyPassword(entry)}>
						<Icon name="copy" size={13} />
						{i18n.t('vault.copy.password')}
					</button>
					{#if entry.username}
						<button type="button" onclick={() => copyUsername(entry)}>
							<Icon name="user" size={13} />
							{i18n.t('vault.copy.username')}
						</button>
					{/if}
					<button
						type="button"
						aria-pressed={shown?.id === entry.id}
						onclick={() => toggleShow(entry)}
					>
						<Icon name={shown?.id === entry.id ? 'eye-off' : 'eye'} size={13} />
						{shown?.id === entry.id ? i18n.t('vault.hide') : i18n.t('vault.show')}
					</button>
					<button type="button" onclick={() => onedit(entry)}>{i18n.t('vault.edit')}</button>
					<button type="button" class="vault-danger" onclick={() => (deleting = entry)}>
						<Icon name="trash" size={13} />
						{i18n.t('vault.delete')}
					</button>
				</div>
			</li>
		{/each}
	</ul>
{/if}

{#if deleting}
	<ConfirmDialog
		title={i18n.t('vault.delete.title')}
		body={i18n.t('vault.delete.body', { title: deleting.title })}
		yes={i18n.t('vault.delete.yes')}
		no={i18n.t('vault.delete.no')}
		onyes={remove}
		onno={() => (deleting = null)}
	/>
{/if}
