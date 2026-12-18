<script lang="ts">
	import { onMount } from 'svelte';

	import favicon from '$lib/assets/favicon.svg';
	// **フォントは同梱する。**CSP が default-src 'self' で、
	// デスクトップアプリはオフラインでも動く必要がある。
	import '@fontsource/zen-kaku-gothic-new/400.css';
	import '@fontsource/zen-kaku-gothic-new/500.css';
	import '@fontsource/zen-kaku-gothic-new/700.css';
	import '@fontsource/jetbrains-mono/400.css';
	import '@fontsource/jetbrains-mono/500.css';
	import '$lib/styles/tokens.css';
	import '$lib/styles/agent-cursor.css';
	import { i18n } from '$lib/i18n/i18n.svelte';
	import { redaction } from '$lib/redaction/redaction.svelte';
	import { session } from '$lib/session.svelte';
	import { terminalReader } from '$lib/terminal-reader.svelte';
	import { TERMINAL_PALETTE } from '$lib/terminal-theme';
	import { textSize } from '$lib/text-size/text-size.svelte';
	import { theme } from '$lib/theme/theme.svelte';

	let { children } = $props();

	onMount(() => {
		// **端末の背景を、色の出どころから CSS へ渡す**（Issue #14 の周辺）。
		// 以前は `tokens.css` と xterm の両方に色があり、**別々の値**でした。
		// **1 か所から配れば、片方だけ直る事故が起きません。**
		document.documentElement.style.setProperty('--terminal-bg', TERMINAL_PALETTE.background);

		theme.init();
		// **`app.html` が既に当てている。**ここは状態を読み戻すためで、
		// 片方だけにすると「保存はされるが次の起動で標準に戻る」になる。
		textSize.init();
		terminalReader.init();
		i18n.init();

		const stops: Array<() => void> = [];

		// **接続状態の購読は、窓が開いている間ずっと生きているここが持ちます**（Issue #8）。
		//
		// 以前はファイルの面（`FileBrowser`）が持っていました。あの部品は
		// ファイルのタブでしか描かれないので、**別のタブへ移った瞬間に購読が止まり、
		// AI が繋いだ／切ったことが画面へ届かなくなっていました**（PRD §4-2）。
		// 端末の面は同じ状態を見て入力を締めるので、そこが古いままになります。
		session.watch().catch(() => {
			/* 購読できないだけ。**画面は出す**（`session_status` で取り直せます）。 */
		});
		stops.push(() => session.unwatch());

		// **撮る前に伏せる**（D26）。ここを繋がないと、伏せる仕組みが在っても働かない
		// （実際に、書いたまま誰も呼んでいない状態が続いた）。
		redaction
			.watch()
			.then((stop) => stops.push(stop))
			.catch(() => {
				/* ブラウザで開いているだけ。**画面は普通に動く。** */
			});
		return () => stops.forEach((stop) => stop());
	});
</script>

<svelte:head>
	<link rel="icon" href={favicon} />
</svelte:head>

{@render children()}
