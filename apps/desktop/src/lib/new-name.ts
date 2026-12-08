/**
 * 人が画面でファイルの名前を変えるときの、新しい名前の検査。
 *
 * **打つのは名前だけ**で、移す先の階層は今見ている所に固定します。
 * `/`（Windows から打った `\` も）を通すと、画面に見えていない場所へ
 * ファイルが動き、「消えた」と見分けがつきません。
 */
export type NameProblem = 'empty' | 'slash' | 'dots' | 'same';

export function newNameProblem(typed: string, current: string): NameProblem | null {
	const name = typed.trim();
	if (name === '') return 'empty';
	if (name.includes('/') || name.includes('\\')) return 'slash';
	if (name === '.' || name === '..') return 'dots';
	if (name === current) return 'same';
	return null;
}
