/**
 * **端末の読み上げ**の入り切り（2026-12-18・アクセシビリティ）。
 *
 * xterm は字を canvas に描くので、そのままでは読み上げソフト（VoiceOver・NVDA）に
 * 何も渡りません。xterm の `screenReaderMode` を入れると、画面の行を読み上げ用の層にも写します。
 *
 * **既定は切。**入れると出力が届くたびに読み上げ用の層も作り直すので、
 * 出力の多いときに重くなります。読み上げを使わない人にその分を払わせません。
 */

/** localStorage の鍵。 */
export const TERMINAL_READER_KEY = 'sshboard-terminal-reader';

/** 当てる先として要るのは、この 2 つだけ（xterm の `Terminal` がこの形を持つ）。 */
export interface ReadableTerminal {
	element: HTMLElement | undefined;
	options: { screenReaderMode?: boolean };
}

export class TerminalReader {
	on = $state(false);

	/** 開いている端末。切り替えたとき、全部に当てる。 */
	#terminals = new Set<ReadableTerminal>();
	#loaded = false;

	/** 端末を作ったら呼ぶ。今の設定を当て、以後の切り替えにもついていかせる。 */
	follow(terminal: ReadableTerminal): void {
		// 子の onMount（端末を作る）は、親（+layout の init）より先に走る。読み戻す前の値で作らない。
		if (!this.#loaded) this.init();
		terminal.options.screenReaderMode = this.on;
		this.#terminals.add(terminal);
	}

	#apply(): void {
		for (const terminal of this.#terminals) {
			// 画面から外れた端末（閉じた・畳んだ）は名簿から外す。閉じた xterm に当てると投げる。
			if (!terminal.element?.isConnected) {
				this.#terminals.delete(terminal);
				continue;
			}
			terminal.options.screenReaderMode = this.on;
		}
	}

	init(): void {
		this.#loaded = true;
		try {
			this.on = localStorage.getItem(TERMINAL_READER_KEY) === 'on';
		} catch {
			// 保存先が使えなくても、既定（切）で動けばよい。
			this.on = false;
		}
	}

	set(on: boolean): void {
		this.on = on;
		this.#apply();
		try {
			localStorage.setItem(TERMINAL_READER_KEY, on ? 'on' : 'off');
		} catch {
			// 保存できなくても、この起動の間は効いている。
		}
	}
}

/** 画面全体で 1 つ。 */
export const terminalReader = new TerminalReader();
