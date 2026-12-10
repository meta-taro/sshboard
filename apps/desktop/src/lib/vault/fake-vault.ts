/**
 * **試験用の、実行体の代わり**（パスワード管理の口だけ）。
 *
 * 画面の部品を描いて確かめる試験から使います。製品の経路では使いません。
 * **出てくる値は、どれも見て分かる偽物です。**
 */
import type {
	BiometricStatus,
	LoginEntry,
	RecoveredEntries,
	VaultFailure,
	VaultStatus
} from './vault';

export const SAMPLE_PASSWORD = 'sample-password-not-real';

export const ENTRIES: LoginEntry[] = [
	{ id: 'a1', title: 'Shop', username: 'demo-user', url: 'https://shop.example.invalid', note: '' },
	{ id: 'b2', title: 'Bank', username: 'someone', url: 'https://bank.example.invalid', note: '' }
];

export function statusOf(over: Partial<VaultStatus> = {}): VaultStatus {
	return {
		unlocked: false,
		biometric: false,
		masterPassword: true,
		totp: false,
		hasFactor: true,
		masterPasswordStored: true,
		relockAfterSecs: 300,
		...over
	};
}

export function failureOf(code: string, over: Partial<VaultFailure> = {}): VaultFailure {
	return { code, attemptsLeft: null, secsLeft: null, limit: null, factor: null, detail: null, ...over };
}

export interface Call {
	readonly cmd: string;
	readonly args: Record<string, unknown> | undefined;
}

export interface FakeVault {
	status: VaultStatus;
	entries: LoginEntry[];
	biometric: BiometricStatus;
	/** 一覧から消えた項目を探したときに、見つかるもの。 */
	recovered: RecoveredEntries;
	/** 命令ごとに、次の 1 回だけ断らせる理由。 */
	refuse: Record<string, VaultFailure>;
	readonly calls: Call[];
	invoke(cmd: string, args?: Record<string, unknown>): Promise<unknown>;
	called(cmd: string): Call[];
}

export function fakeVault(start: Partial<VaultStatus> = {}): FakeVault {
	const fake: FakeVault = {
		status: statusOf(start),
		entries: [...ENTRIES],
		biometric: { available: true, reason: null },
		recovered: { titles: [], skipped: 0 },
		refuse: {},
		calls: [],
		called: (cmd) => fake.calls.filter((call) => call.cmd === cmd),
		invoke: async (cmd, args) => {
			fake.calls.push({ cmd, args });
			const refusal = fake.refuse[cmd];
			if (refusal) {
				delete fake.refuse[cmd];
				throw refusal;
			}
			switch (cmd) {
				case 'vault_status':
					return fake.status;
				case 'vault_biometric_available':
					return fake.biometric;
				case 'vault_entries':
					if (!fake.status.unlocked) throw failureOf('locked');
					return fake.entries;
				case 'vault_unlock':
					fake.status = { ...fake.status, unlocked: true };
					return null;
				case 'vault_lock':
					fake.status = { ...fake.status, unlocked: false };
					return null;
				case 'vault_touch':
					return fake.status.unlocked;
				case 'vault_reveal':
					return SAMPLE_PASSWORD;
				case 'vault_copy_password':
					return 30;
				case 'vault_remove':
					fake.entries = fake.entries.filter((entry) => entry.id !== args?.id);
					return null;
				case 'vault_recover_dropped':
					fake.entries = [
						...fake.entries,
						...fake.recovered.titles.map((title, n) => ({
							id: `recovered-${n}`,
							title,
							username: '',
							url: '',
							note: ''
						}))
					];
					return fake.recovered;
				case 'vault_set_factor': {
					const factor = String(args?.factor) as 'biometric' | 'masterPassword' | 'totp';
					fake.status = { ...fake.status, [factor]: Boolean(args?.enabled), hasFactor: true };
					return null;
				}
				case 'vault_set_master_password':
					fake.status = {
						...fake.status,
						masterPassword: true,
						masterPasswordStored: true,
						hasFactor: true
					};
					return null;
				case 'vault_totp_begin':
					return {
						label: 'sshboard-passwords',
						qrSvg: '<svg xmlns="http://www.w3.org/2000/svg" data-fake-qr="yes"></svg>',
						manual: 'TEST TEST TEST TEST'
					};
				case 'vault_totp_confirm':
					fake.status = { ...fake.status, totp: true, hasFactor: true };
					return null;
				default:
					return null;
			}
		}
	};
	return fake;
}
