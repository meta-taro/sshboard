<!--
	**書き込み許可ディレクトリの中のリンクと、その着く先**（2026-12-24）。

	外の席から、許可ディレクトリの中のリンクを通した AI の書き込みが断られた報告があった。
	断るのは狙いどおりだが、断られてから気づくのでは遅いので、人が先に見られるようにする。

	- **押したときだけ調べる**（サーバーで `find` を走らせるので、開くたびには走らせない）
	- 調べるのは**保存した一覧**（実行体が持っている許可）。下書きではない
	- 外へ出るリンクは、色だけでなく字で言う
-->
<script lang="ts">
	import { invoke } from '@tauri-apps/api/core';

	import FailureNote from '$lib/components/FailureNote.svelte';
	import Icon from '$lib/components/Icon.svelte';
	import { i18n } from '$lib/i18n/i18n.svelte';
	import type { MessageKey } from '$lib/i18n/messages';
	import { shownFailure, type ShownFailure } from '$lib/screen-failure';

	interface Props {
		/** 調べる接続の識別子。 */
		connection: string;
	}

	type Lands = 'inside' | 'outside' | 'nowhere';

	interface ShownLink {
		path: string;
		spelled: string | null;
		lands: Lands;
		real: string | null;
	}

	interface Found {
		links: ShownLink[];
		cutShort: boolean;
	}

	let { connection }: Props = $props();

	let found = $state<Found | null>(null);
	let failure = $state<ShownFailure | null>(null);
	let busy = $state(false);

	const WORD: Record<Lands, MessageKey> = {
		inside: 'conn.links.inside',
		outside: 'conn.links.outside',
		nowhere: 'conn.links.nowhere'
	};

	async function check() {
		busy = true;
		failure = null;
		try {
			found = await invoke<Found>('remote_fence_links', { connection });
		} catch (error: unknown) {
			found = null;
			const shown = shownFailure(error, (key, vars) => i18n.t(key, vars));
			failure = { text: i18n.t('conn.links.fail', { detail: shown.text }), detail: shown.detail };
		} finally {
			busy = false;
		}
	}

	/** 先が解けたらそれを、無ければリンクに書いてある綴りを見せる。 */
	function whereTo(link: ShownLink): string {
		return link.real ?? link.spelled ?? '';
	}
</script>

<div class="fence-links">
	<div class="head">
		<button type="button" onclick={check} disabled={busy}>
			<Icon name="link" size={12} />
			{i18n.t('conn.links.check')}
		</button>
		<small>{i18n.t('conn.links.what')}</small>
	</div>

	{#if failure}
		<FailureNote {failure} />
	{/if}

	{#if found}
		{#if found.links.length === 0}
			<p class="none">{i18n.t('conn.links.none')}</p>
		{:else}
			<ul>
				{#each found.links as link (link.path)}
					<li class:outside={link.lands === 'outside'} class:nowhere={link.lands === 'nowhere'}>
						<span class="path" data-secret>{link.path}</span>
						<span class="arrow" aria-hidden="true">→</span>
						<span class="path" data-secret>{whereTo(link)}</span>
						<span class="word">
							{#if link.lands === 'outside'}<Icon name="warning" size={12} />{/if}
							{i18n.t(WORD[link.lands])}
						</span>
					</li>
				{/each}
			</ul>
			{#if found.cutShort}
				<p class="cut">{i18n.t('conn.links.cut', { count: String(found.links.length) })}</p>
			{/if}
		{/if}
	{/if}
</div>

<style>
	.fence-links {
		display: flex;
		flex-direction: column;
		gap: 0.35rem;
		min-width: 0;
	}

	.head {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 0.5rem;
		min-width: 0;
	}

	/* 接続の画面の釦と同じ錠剤（ConnectionManager の `button`）。素の釦を混ぜない。 */
	.head button {
		display: inline-flex;
		align-items: center;
		gap: 0.35rem;
		font: inherit;
		font-size: var(--text-control);
		color: var(--fg);
		background: var(--shell-bg);
		border: 0;
		box-shadow: inset 0 0 0 1px var(--hairline-strong);
		min-height: var(--control-h);
		padding: 0 var(--control-px);
		border-radius: var(--r-pill);
		cursor: pointer;
	}

	.head button:hover {
		background: var(--surface);
	}

	.head button:disabled {
		opacity: 0.45;
		cursor: default;
	}

	.head button:focus-visible {
		outline: 2px solid var(--accent);
		outline-offset: 2px;
	}

	ul {
		list-style: none;
		margin: 0;
		padding: 0;
		display: flex;
		flex-direction: column;
		gap: 0.2rem;
		max-height: 12rem;
		overflow: auto;
	}

	li {
		display: flex;
		flex-wrap: wrap;
		align-items: baseline;
		gap: 0.3rem;
		font-size: var(--text-xs);
		color: var(--fg-muted);
		min-width: 0;
	}

	.path {
		font-family: var(--font-mono);
		overflow-wrap: anywhere;
		min-width: 0;
	}

	.word {
		display: inline-flex;
		align-items: center;
		gap: 0.2rem;
	}

	/* **外へ出るリンクだけ目立たせる。**中に着くものまで光らせると、本物が埋もれる。 */
	li.outside .word {
		color: var(--warning);
		font-weight: 600;
	}

	li.nowhere .word {
		color: var(--fg-faint);
	}

	.none,
	.cut {
		margin: 0;
		font-size: var(--text-xs);
		color: var(--fg-muted);
	}
</style>
