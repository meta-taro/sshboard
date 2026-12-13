/**
 * **ヘッダーの並びを、測って選ぶ。**
 *
 * 画面で描いて測る試験は `tests/layout/header.spec.ts` に在ります。
 * ここでは、**どの順に試して、どれも入らないときに何を選ぶか**だけを確かめます
 * （描かずに確かめられる所）。
 */
import { describe, expect, test } from 'vitest';

import { candidatesFor, chooseFit, type HeaderFit } from './header-fit';

function fitsOnly(...fitting: HeaderFit[]): (fit: HeaderFit) => boolean {
	return (fit) => fitting.includes(fit);
}

describe('窓の幅ごとに試してよい並び', () => {
	test('tries the roomy arrangement only above 1500px', () => {
		expect(candidatesFor(1501)).toEqual(['wide', 'compact', 'tight']);
		// 入るとしても、狭い窓では詰めない並びにしない（これまでの見た目を変えない）。
		expect(candidatesFor(1500)).toEqual(['compact', 'tight']);
	});

	test('drops the decorations only where one row is promised', () => {
		expect(candidatesFor(1240)).toEqual(['compact', 'tight']);
		// 1240px より狭い窓は折り返してよい。そこでは飾りを外さない。
		expect(candidatesFor(1239)).toEqual(['compact']);
	});
});

describe('ヘッダーの並びの選び方', () => {
	const ALL = candidatesFor(1501);

	test('keeps the roomy arrangement when it fits', () => {
		expect(chooseFit(ALL, fitsOnly('wide', 'compact', 'tight'))).toBe('wide');
	});

	test('falls back to the compact arrangement when the roomy one wraps', () => {
		// 幅の広い書体だと、広い窓でも詰めない並びが入らないことがある。
		expect(chooseFit(ALL, fitsOnly('compact', 'tight'))).toBe('compact');
	});

	test('drops the decorations only when the compact arrangement also wraps', () => {
		expect(chooseFit(ALL, fitsOnly('tight'))).toBe('tight');
		expect(chooseFit(candidatesFor(1240), fitsOnly('tight'))).toBe('tight');
	});

	test('never tries an arrangement it was not offered', () => {
		expect(chooseFit(candidatesFor(1240), fitsOnly('wide', 'compact', 'tight'))).toBe('compact');
		expect(chooseFit(candidatesFor(1000), fitsOnly('tight'))).toBe('compact');
	});

	test('keeps the decorations when dropping them does not save a row', () => {
		// どれも 1 段に入らないなら、削っても得が無い。折り返すのは同じなので飾りは残す。
		expect(chooseFit(ALL, fitsOnly())).toBe('compact');
		expect(chooseFit(candidatesFor(1240), fitsOnly())).toBe('compact');
	});

	test('stops measuring at the first arrangement that fits', () => {
		const tried: HeaderFit[] = [];
		chooseFit(ALL, (fit) => {
			tried.push(fit);
			return fit === 'compact';
		});
		expect(tried).toEqual(['wide', 'compact']);
	});
});
