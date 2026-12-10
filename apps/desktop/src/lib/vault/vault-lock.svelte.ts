/**
 * **パスワード管理を、面の外から閉じる口。**
 *
 * 人が［画面を伏せる］を押したら、パスワードの面が出ていなくても閉じます
 * （画面を人に見せる前に押す釦なので、開けたままにしません）。
 * 面が出ていれば、`count` が変わったのを見て、入口の表示へ戻ります。
 */
import { invoke } from '@tauri-apps/api/core';

class VaultLock {
	/** 外から閉じた回数。**面はこれが変わったら、状態を読み直します。** */
	count = $state(0);

	async now(): Promise<void> {
		await invoke('vault_lock');
		this.count += 1;
	}
}

export const vaultLock = new VaultLock();
