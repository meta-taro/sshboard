/**
 * **パスワード管理の、画面の側の型と決まりごと。**
 *
 * 実行体（`vault_cmd`）とやり取りする形をここに 1 か所で置きます。
 * **パスワードそのものは、この型のどこにも入っていません** —— 一覧は題・ユーザー名・URL・メモだけで、
 * パスワードは人が［表示］を押したときだけ、その 1 件ぶんが渡ってきます。
 */
import { FALLBACK, type MessageKey } from '$lib/i18n/messages';

/** 解錠の状態と設定（`vault_status`）。 */
export interface VaultStatus {
	readonly unlocked: boolean;
	readonly biometric: boolean;
	readonly masterPassword: boolean;
	readonly totp: boolean;
	/** 手段が 1 つでも選ばれているか。まだなら、最初の設定を案内します。 */
	readonly hasFactor: boolean;
	/** マスターパスワードが置いてあるか（変えるときに、いまのものを聞くため）。 */
	readonly masterPasswordStored: boolean;
	/** 使わないまま、この秒数が過ぎると閉じます。0 は「毎回聞く」。 */
	readonly relockAfterSecs: number;
}

/** 1 件の項目。**パスワードは持ちません。** */
export interface LoginEntry {
	readonly id: string;
	readonly title: string;
	readonly username: string;
	readonly url: string;
	readonly note: string;
}

/** 一覧から消えた項目を探した結果（`vault_recover_dropped`）。 */
export interface RecoveredEntries {
	/** 一覧へ戻した項目の題。 */
	readonly titles: readonly string[];
	/** 読めないので戻さなかった件数（触っていません）。 */
	readonly skipped: number;
}

/** 足す・直すときに渡す欄。 */
export type EntryInput = Omit<LoginEntry, 'id'>;

/** 認証アプリの登録で出すもの（`vault_totp_begin`）。 */
export interface TotpSetup {
	readonly label: string;
	readonly qrSvg: string;
	readonly manual: string;
}

/** この機械で生体認証を使えるか（`vault_biometric_available`）。 */
export interface BiometricStatus {
	readonly available: boolean;
	readonly reason: string | null;
}

export type FactorName = 'biometric' | 'masterPassword' | 'totp';

/** 実行体が断った理由。**文ではなく符丁**で届きます。 */
export interface VaultFailure {
	readonly code: string;
	readonly attemptsLeft: number | null;
	readonly secsLeft: number | null;
	readonly limit: number | null;
	readonly factor: FactorName | null;
	readonly detail: string | null;
}

export type Translate = (key: MessageKey, vars?: Record<string, string | number>) => string;

/** 画面に出したパスワードを隠すまで。 */
export const REVEAL_HIDE_MS = 30_000;
/** 使っていることを実行体へ伝える間隔（打鍵のたびには呼ばない）。 */
export const TOUCH_EVERY_MS = 20_000;
/** 「毎回聞く」設定のとき、開いてから閉じるまで（実行体の側と同じ長さ）。 */
const ONE_SHOT_MS = 60_000;

/** 手段の名前の鍵。 */
export const FACTOR_LABEL: Record<FactorName, MessageKey> = {
	biometric: 'vault.factor.biometric',
	masterPassword: 'vault.factor.master',
	totp: 'vault.factor.totp'
};

export function isVaultFailure(error: unknown): error is VaultFailure {
	return (
		typeof error === 'object' &&
		error !== null &&
		typeof (error as { code?: unknown }).code === 'string'
	);
}

/** 閉じている（または、手段がまだ無い）ために断られたか。**入口へ戻す合図。** */
export function isLockedFailure(error: unknown): boolean {
	return isVaultFailure(error) && (error.code === 'locked' || error.code === 'noFactor');
}

/**
 * 断った理由を、いまの言語の文にする。
 *
 * **知らない符丁でも、鍵をそのまま出しません**（「アプリの中の不具合」として符丁を添える）。
 */
export function failureText(error: unknown, t: Translate): string {
	if (!isVaultFailure(error)) {
		return error instanceof Error ? error.message : String(error);
	}
	const key = `vault.error.${error.code}`;
	if (!(key in FALLBACK)) {
		return t('vault.error.internal', { detail: error.code });
	}
	return t(key as MessageKey, {
		left: error.attemptsLeft ?? 0,
		secs: error.secsLeft ?? 0,
		limit: error.limit ?? 0,
		factor: error.factor ? t(FACTOR_LABEL[error.factor]) : '',
		detail: error.detail ?? ''
	});
}

/**
 * 題・ユーザー名・URL で探し、題の順に並べる（元の並びは変えません）。
 * **パスワードは画面に無いので、探せません。**
 */
export function matching(entries: readonly LoginEntry[], query: string): LoginEntry[] {
	const wanted = query.trim().toLowerCase();
	const found =
		wanted === ''
			? [...entries]
			: entries.filter((entry) =>
					[entry.title, entry.username, entry.url].some((field) =>
						field.toLowerCase().includes(wanted)
					)
				);
	return found.sort((a, b) => a.title.localeCompare(b.title, undefined, { sensitivity: 'base' }));
}

/** 生体認証だけで開く設定か。**読み取りが使えなくなると、開けられなくなります。** */
export function isBiometricOnly(status: VaultStatus): boolean {
	return status.biometric && !status.masterPassword && !status.totp;
}

/** 使わないまま、何ミリ秒で閉じるか。 */
export function idleMs(status: VaultStatus): number {
	return status.relockAfterSecs > 0 ? status.relockAfterSecs * 1000 : ONE_SHOT_MS;
}
