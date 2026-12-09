/**
 * **変換を確定する Enter かどうか**（日本語・中国語・韓国語などの入力）。
 *
 * 変換中の Enter は「この字で確定」であって「送る」ではありません。
 * ここを見ないと、**打ちかけの名前でファイルの名前が変わり、フォルダが作られます。**
 *
 * `isComposing` だけでは足りません —— WebKit（macOS の画面）は、確定の Enter を
 * `isComposing: false` で出します。そのときも `keyCode` は 229 のままなので、両方を見ます。
 */
const IME_KEY_CODE = 229;

export function isComposingKey(event: KeyboardEvent): boolean {
	return event.isComposing || event.keyCode === IME_KEY_CODE;
}
