/**
 * 画面で打つ権限の形の検査。**8 進数 3〜4 桁だけ**（`644` / `0750`）。
 *
 * `u+x` のような書き方は通しません。どの桁が変わるのかが画面に見えないまま
 * 送ることになるためです。Rust 側（`parse_mode`）も同じ線で断ります。
 */
export function isFileMode(typed: string): boolean {
	return /^[0-7]{3,4}$/.test(typed.trim());
}
