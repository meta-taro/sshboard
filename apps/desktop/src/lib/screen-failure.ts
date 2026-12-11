/**
 * **断られた理由を、表示の言語の文にする**（Issue #35・#38）。
 *
 * ファイルの面と端末の面から始め、接続の管理・提案・点検・出先の許可へ広げました。
 *
 * 実行体（`screen_failure.rs`）は、文ではなく符丁（`code`）と値を返します。
 * 以前は実行体の日本語の文をそのまま赤い帯へ流していたので、英語やドイツ語の画面でも
 * 日本語で出て、AI に向けた書き方（強調の記号・ツール名）も混ざっていました。
 *
 * - 文は `fail.<code>` の鍵で引きます（11 言語）
 * - 符丁の無い理由・この画面がまだ知らない符丁は、短い文と「詳細」に分けます。
 *   **元の文は詳細に残る**ので、何も失われません
 * - 符丁を持たない失敗（文字列・`Error`）は、今までどおりそのまま出します
 */
import { asConnectFailure, readableFailure } from '$lib/connect-failure';
import { FALLBACK, type MessageKey } from '$lib/i18n/messages';
import { humanSize } from '$lib/session.svelte';

/** 実行体が断った理由。**文ではなく符丁**で届きます。 */
export interface ScreenFailure {
	readonly code: string;
	readonly path?: string | null;
	/** 何件かまとめて送ったうちの、どれで止まったか。 */
	readonly item?: string | null;
	/** 接続の識別子。 */
	readonly id?: string | null;
	readonly count?: number | null;
	readonly limit?: number | null;
	/** 元の文や、OS・サーバーが言った理由。**「詳細」の中にだけ出します。** */
	readonly detail?: string | null;
}

/** 画面に出す形。短い文と、畳んでおく詳細。 */
export interface ShownFailure {
	readonly text: string;
	readonly detail: string | null;
}

export type Translate = (key: MessageKey, vars?: Record<string, string | number>) => string;

export function isScreenFailure(error: unknown): error is ScreenFailure {
	return (
		typeof error === 'object' &&
		error !== null &&
		typeof (error as { code?: unknown }).code === 'string'
	);
}

/** その符丁の文の鍵。**無ければ `null`**（この画面がまだ知らない符丁）。 */
function keyFor(failure: ScreenFailure): MessageKey | null {
	const key = `fail.${failure.code}`;
	return key in FALLBACK ? (key as MessageKey) : null;
}

function known(failure: ScreenFailure, key: MessageKey, t: Translate): ShownFailure {
	const sentence = t(key, {
		path: failure.path ?? '',
		item: failure.item ?? '',
		id: failure.id ?? '',
		count: failure.count ?? 0,
		limit: failure.limit ?? 0,
		size: humanSize(failure.limit ?? 0)
	});
	// どれで止まったかは頭に添える。**文がもう名前を言っているなら、重ねない。**
	const namesItem = FALLBACK[key].includes('{item}');
	const text =
		failure.item && !namesItem ? t('fail.item', { item: failure.item, text: sentence }) : sentence;
	return { text, detail: failure.detail ?? null };
}

/**
 * 断られた理由を、いまの言語の文と詳細にする。
 *
 * **知らない符丁でも、鍵や `[object Object]` をそのまま出しません。**
 */
export function shownFailure(error: unknown, t: Translate): ShownFailure {
	// 繋ぐ口は、問い（ホスト鍵・パスフレーズ）と分けるために別の形で返します。
	// 「それ以外」の中に符丁が入っているので、そちらを文にします（Issue #38）。
	const connect = asConnectFailure(error);
	if (connect?.kind === 'other' && isScreenFailure(connect.failure)) {
		return shownFailure(connect.failure, t);
	}
	if (!isScreenFailure(error)) return { text: readableFailure(error), detail: null };

	const key = keyFor(error);
	if (key !== null && error.code !== 'other') return known(error, key, t);

	// `other` は元の文だけ。知らない符丁は、符丁も添える（報告のときに手掛かりになる）。
	const raw = error.detail ?? null;
	const detail = error.code === 'other' ? raw : raw ? `${error.code}: ${raw}` : error.code;
	return { text: t('fail.other'), detail };
}
