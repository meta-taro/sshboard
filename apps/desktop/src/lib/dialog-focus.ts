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
