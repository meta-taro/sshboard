import { describe, expect, test } from 'vitest';

import { newNameProblem } from './new-name';

/**
 * **改名で打つのは名前だけ。**`/` を入れると別の階層へ動かすことになり、
 * 画面に見えていない場所へファイルが消えます。`.` と `..` は名前ではありません。
 */
describe('newNameProblem', () => {
	test('accepts a plain name that differs from the current one', () => {
		expect(newNameProblem('a.conf.bak', 'a.conf')).toBeNull();
	});

	test('refuses an empty or blank name', () => {
		expect(newNameProblem('', 'a.conf')).toBe('empty');
		expect(newNameProblem('   ', 'a.conf')).toBe('empty');
	});

	test('refuses a slash so the file cannot leave the directory on screen', () => {
		expect(newNameProblem('../a.conf', 'a.conf')).toBe('slash');
		expect(newNameProblem('sub/a.conf', 'a.conf')).toBe('slash');
		expect(newNameProblem('sub\\a.conf', 'a.conf')).toBe('slash');
	});

	test('refuses . and ..', () => {
		expect(newNameProblem('.', 'a.conf')).toBe('dots');
		expect(newNameProblem('..', 'a.conf')).toBe('dots');
	});

	test('refuses the same name as before', () => {
		expect(newNameProblem('a.conf', 'a.conf')).toBe('same');
		expect(newNameProblem(' a.conf ', 'a.conf')).toBe('same');
	});
});
