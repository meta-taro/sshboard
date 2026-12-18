/**
 * **箱が開いたら、焦点を安全な側の釦へ。閉じたら、開く前に居た所へ返す。**
 *
 * 箱が出ても焦点が裏の画面に残ると、キーボードの人は Tab を何度も押さないと答えられず、
 * 閉じたあとは焦点の行き先が無くなります。
 *
 * **置く先は「やらない」側**（いいえ・閉じる）—— 開いた勢いの Enter で、やったことにしない。
 *
 * 使い方は、その釦に `use:safeFocus` を付けるだけ（Svelte のアクション）。
 *
 * **人が自分で開いた箱にだけ使います。**AI が出す案の箱には付けません ——
 * あれは人が端末で打っている最中に出るので、焦点を取ると、打っていたキーが箱に入ります。
 */
export function safeFocus(node: HTMLElement): { destroy: () => void } {
	const before = document.activeElement instanceof HTMLElement ? document.activeElement : null;
	node.focus();
	return {
		destroy() {
			// **居た所が無くなっていたら、何もしない**（無い要素へは返せない）。
			if (before !== null && before.isConnected) before.focus();
		}
	};
}

/** Tab で辿れる物。jsdom でも測れるように、見た目ではなく属性で選ぶ。 */
const FOCUSABLE =
	'a[href], button:not([disabled]), input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]';

function focusables(root: HTMLElement): HTMLElement[] {
	return [...root.querySelectorAll<HTMLElement>(FOCUSABLE)].filter(
		(el) =>
			el.tabIndex >= 0 &&
			!el.closest('[hidden], [inert]') &&
			// 描いていない物（display: none）は Tab で辿れない。jsdom には無いので、その場合は見えている扱い。
			(typeof el.checkVisibility !== 'function' || el.checkVisibility())
	);
}

/**
 * **窓の中に焦点を閉じ込める**（2026-12-18・アクセシビリティ）。
 *
 * - 開いたとき、焦点が外に在れば窓の最初の押せる物へ。**中に在れば触らない**
 *   （`safeFocus` が「やらない」側へ置いたのを上書きしない）
 * - Tab / Shift+Tab は、端で反対の端へ回す（裏の画面へ抜けない）
 * - 閉じたら、開く前に居た所へ返す
 *
 * **`take: false`** は AI の案の箱。人が端末で打っている最中に出るので、
 * 開いたときに焦点を取りません（取ると、打っていたキーが箱に入る）。
 * 人が自分で箱へ入ったあとは、同じく中で回します。
 *
 * 使い方は、窓の要素に `use:keepFocusInside` を付けるだけ。
 */
export function keepFocusInside(
	node: HTMLElement,
	options: { take?: boolean } = {}
): { destroy: () => void } {
	const take = options.take ?? true;
	const before = document.activeElement instanceof HTMLElement ? document.activeElement : null;
	if (take && !node.contains(document.activeElement)) {
		const first = focusables(node)[0];
		if (first) {
			first.focus();
		} else {
			// 押せる物が無い窓でも、読み上げが窓を読めるように窓そのものへ。
			node.tabIndex = -1;
			node.focus();
		}
	}

	function onKeydown(event: KeyboardEvent): void {
		if (event.key !== 'Tab') return;
		const list = focusables(node);
		if (list.length === 0) return;
		// **行き先はいつもこちらで決める。**WebKit（macOS）は既定で Tab がリンクに止まらず、
		// 端がリンクの窓では「最後の物」に届く前に裏へ抜けていました。
		event.preventDefault();
		const at = list.indexOf(document.activeElement as HTMLElement);
		const step = event.shiftKey ? -1 : 1;
		const from = at === -1 ? (event.shiftKey ? 0 : -1) : at;
		list[(from + step + list.length) % list.length].focus();
	}
	node.addEventListener('keydown', onKeydown);

	return {
		destroy() {
			node.removeEventListener('keydown', onKeydown);
			if (take && before !== null && before.isConnected) before.focus();
		}
	};
}
