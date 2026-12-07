/**
 * **問いが何分待っているかを出す**（2026-12-07・別の席からの報告）。
 *
 * 時間で課金される測定機を立てたあと、人がホスト鍵の確認に約 30 分気づかず、
 * その分を捨てました。出ているだけの問いは、どれだけ待たせているかが読めません。
 */
import { cleanup, render, screen } from '@testing-library/svelte';
import { tick } from 'svelte';
import { afterEach, beforeEach, describe, expect, test, vi } from 'vitest';

import { i18n } from '$lib/i18n/i18n.svelte';

import WaitingFor from './WaitingFor.svelte';

beforeEach(() => {
	vi.useFakeTimers();
});

afterEach(() => {
	cleanup();
	vi.useRealTimers();
});

describe('問いの待ち時間', () => {
	test('says nothing during the first minute', () => {
		render(WaitingFor);
		expect(screen.queryByText(/./)).toBeNull();
	});

	test('counts the minutes the question has been waiting', async () => {
		render(WaitingFor);
		vi.advanceTimersByTime(3 * 60 * 1000 + 5000);
		await tick();
		expect(screen.getByText(i18n.t('waiting.minutes', { count: 3 }))).toBeTruthy();
	});
});
