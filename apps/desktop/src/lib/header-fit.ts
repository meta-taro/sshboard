/**
 * **ヘッダーの並びを、幅の決め打ちではなく、測って選ぶ。**
 *
 * 以前は「窓が 1500px 以下なら詰める」という境目だけでした。境目は macOS と Windows の
 * 標準の書体で測って決めた値です。ところが `system-ui` が何になるかは OS が決めるので、
 * Linux（DejaVu Sans など、字の幅が 1 割ほど広い書体）では、同じ文言が同じ幅に入らず、
 * 1501px でも 1240px でも札が 2 段目へ落ちました。
 *
 * ここでは**実際に並べてみて、1 段に入るいちばんゆったりした並び**を選びます。
 *
 * - `wide` …… 詰めない並び
 * - `compact` …… 隙間を詰め、長い文言を短い言い方にする
 * - `tight` …… さらにタブの印（飾り）を外す。**製品名・タブの文言・MCP の字は削らない**
 *
 * これまでの境目で 1 段に入っていた書体（macOS と Windows の標準の書体）では、
 * これまでどおり 1500px を境に `wide` と `compact` になり、`tight` にはなりません。
 *
 * 見た目の規則は `+page.svelte` の `data-fit` の所に在ります。
 */
export type HeaderFit = 'wide' | 'compact' | 'tight';

/**
 * この幅までは、入るとしても詰めない並びにしない。
 * macOS と Windows の書体で、いちばん長い言語が詰めずに 1 段へ入る幅（Issue #37）。
 * 変えるときは `tests/layout/header.spec.ts` の幅も一緒に直すこと。
 */
export const COMPACT_MAX_WIDTH_PX = 1500;

/**
 * **1 段に収める約束は、この幅から上。**Windows の窓でよく在る幅で、これより狭い窓は
 * 折り返してよいことにしてあります（× は右上に釘付けなので、折り返しても消えない）。
 * 飾りを外すのはこの幅から上だけ —— 狭い窓のこれまでの見た目は変えません。
 */
export const ONE_ROW_MIN_WIDTH_PX = 1240;

/** その窓の幅で試してよい並び。ゆったりした順。 */
export function candidatesFor(windowWidthPx: number): readonly HeaderFit[] {
	if (windowWidthPx > COMPACT_MAX_WIDTH_PX) return ['wide', 'compact', 'tight'];
	if (windowWidthPx >= ONE_ROW_MIN_WIDTH_PX) return ['compact', 'tight'];
	return ['compact'];
}

/**
 * 順に試し、最初に 1 段へ入った並びを返す。
 *
 * どれも入らないときは `compact`。**削っても段が減らないなら、飾りは残します。**
 */
export function chooseFit(
	candidates: readonly HeaderFit[],
	fitsOneRow: (fit: HeaderFit) => boolean
): HeaderFit {
	return candidates.find(fitsOneRow) ?? 'compact';
}

/** 折り返しの流れに乗っている子だけ（右上に釘付けの窓の操作と、描かれていないものは除く）。 */
function flowChildren(header: HTMLElement): HTMLElement[] {
	return [...header.children].filter((child): child is HTMLElement => {
		if (!(child instanceof HTMLElement)) return false;
		if (child.offsetWidth === 0 && child.offsetHeight === 0) return false;
		const position = getComputedStyle(child).position;
		return position !== 'absolute' && position !== 'fixed';
	});
}

/**
 * **同じ段 ＝ 縦の範囲が全員で重なる。**高さの違う札が混ざるので、上端の一致では測らない
 * （`tests/layout/header.spec.ts` と同じ測り方）。
 */
function isOneRow(header: HTMLElement): boolean {
	const children = flowChildren(header);
	if (children.length === 0) return true;
	const highestBottom = Math.min(...children.map((child) => child.offsetTop + child.offsetHeight));
	return children.every((child) => child.offsetTop < highestBottom);
}

/**
 * ヘッダーに付ける（`use:fitHeader`）。並びを `data-fit` に書き、幅か中身が変わるたびに選び直す。
 *
 * - **窓の幅が変わったとき**と**札の中身が書き換わったとき**（言語・MCP の文言・札の増減）は、
 *   その場で選び直す（描く前に済むので、ちらつかない）
 * - **それ以外で札の幅が変わったとき**（文字の大きさ・書体の読み込み）は、
 *   次の描画の手前で選び直す。`ResizeObserver` の中で並びを変えると、
 *   見張っている札の幅がその場で変わり、ブラウザが「通知しきれなかった」という
 *   エラーを窓へ投げるため
 */
export function fitHeader(header: HTMLElement): { destroy: () => void } {
	let pendingFrame: number | null = null;

	const refit = (): void => {
		const fit = chooseFit(candidatesFor(window.innerWidth), (candidate) => {
			header.dataset.fit = candidate;
			return isOneRow(header);
		});
		header.dataset.fit = fit;
	};

	const refitBeforeNextPaint = (): void => {
		if (pendingFrame !== null) return;
		pendingFrame = requestAnimationFrame(() => {
			pendingFrame = null;
			refit();
		});
	};

	const sizes = new ResizeObserver(refitBeforeNextPaint);
	const watchChildren = (): void => {
		sizes.disconnect();
		for (const child of header.children) sizes.observe(child);
	};
	// 札が増減したら（期限付きの許可の札など）見張る相手も取り直す。
	// 並びを試すときに書き換えるのは `data-fit`（属性）だけなので、ここへは戻ってこない。
	const contents = new MutationObserver(() => {
		watchChildren();
		refit();
	});

	refit();
	watchChildren();
	contents.observe(header, { childList: true, characterData: true, subtree: true });
	window.addEventListener('resize', refit);

	return {
		destroy: () => {
			if (pendingFrame !== null) cancelAnimationFrame(pendingFrame);
			sizes.disconnect();
			contents.disconnect();
			window.removeEventListener('resize', refit);
		}
	};
}
