/**
 * **パスワードを作る**（項目の欄の［生成］）。
 *
 * - 乱数は OS のもの（`crypto.getRandomValues`）。**`Math.random` は使いません。**
 * - 見間違えやすい字（`0` と `O`、`1` と `l` と `I` と `|`）は入れません。
 *   別の機械へ手で打ち写すことがあるためです。
 * - 小文字・大文字・数字・記号を、必ず 1 つずつ含めます（そうなるまで作り直します）。
 */

/** 作る長さ。 */
export const GENERATED_LENGTH = 20;

const LOWER = 'abcdefghijkmnopqrstuvwxyz';
const UPPER = 'ABCDEFGHJKLMNPQRSTUVWXYZ';
const DIGITS = '23456789';
const SYMBOLS = '!#$%&*+-=?@^_';
const CLASSES = [LOWER, UPPER, DIGITS, SYMBOLS] as const;
const ALPHABET = CLASSES.join('');

/** 32 ビットの数が取りうる個数。 */
const RANGE = 0x1_0000_0000;
/** **これ以上の数は捨てる。**そのまま使うと、前の方の字が少しだけ出やすくなります。 */
const UNBIASED_BELOW = RANGE - (RANGE % ALPHABET.length);

/** 渡された入れ物を、乱数で埋める。 */
export type Fill = (into: Uint32Array<ArrayBuffer>) => void;

const osRandom: Fill = (into) => {
	crypto.getRandomValues(into);
};

function hasEveryClass(text: string): boolean {
	return CLASSES.every((letters) => [...text].some((letter) => letters.includes(letter)));
}

function draw(length: number, fill: Fill): string {
	const letters: string[] = [];
	while (letters.length < length) {
		const numbers = new Uint32Array(length);
		fill(numbers);
		for (const number of numbers) {
			if (number >= UNBIASED_BELOW || letters.length >= length) continue;
			letters.push(ALPHABET[number % ALPHABET.length]);
		}
	}
	return letters.join('');
}

export function generatePassword(length: number = GENERATED_LENGTH, fill: Fill = osRandom): string {
	let made = draw(length, fill);
	while (!hasEveryClass(made)) made = draw(length, fill);
	return made;
}
