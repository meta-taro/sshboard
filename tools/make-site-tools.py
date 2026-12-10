#!/usr/bin/env python3
"""配布ページへ出す MCP 道具の一覧を、**コードから**作る。

**手で持つと必ずずれます。**道具を 1 本足してページを直し忘れると、
外へ向けた 1 枚だけが嘘になり、**しかも誰も気づきません。**

出すのは `site/tools.json`。ページの JS がこれを読んで表を描きます。
`pages.yml` が出す前に毎回走らせるので、**古い一覧が配られることはありません。**

道具の説明は**英語のままにします。**これは AI が実際に読む文字列そのもので、
訳して載せると「載っているもの」と「届くもの」が別になります。
"""

import json
import re
import sys
from pathlib import Path

# **出力を UTF-8 に固定する**（2026-09-25）。
# Windows の Python は標準出力の既定が cp1252 で、**日本語を 1 文字出した瞬間に
# `UnicodeEncodeError` で死にます。**この道具はいま ubuntu でしか走っていませんが、
# 同じ日に `check-css-tokens.py` が Windows の CI を落としたので、揃えておきます。
for _stream in (sys.stdout, sys.stderr):
    _reconfigure = getattr(_stream, "reconfigure", None)
    if _reconfigure is not None:
        _reconfigure(encoding="utf-8")

ROOT = Path(__file__).resolve().parent.parent
SOURCES = [
    ROOT / "crates/sshboard-mcp/src/ssh_tools.rs",
    ROOT / "crates/sshboard-mcp/src/server.rs",
    ROOT / "crates/sshboard-mcp/src/check_tools.rs",
    ROOT / "crates/sshboard-mcp/src/agent_screen.rs",
    ROOT / "crates/sshboard-mcp/src/login_tools.rs",
]

# **束の名前と並びは人が決める。**コードの並び順は実装の都合で変わるため。
# ここに無い道具が在ったら落とす —— 足したのに分類し忘れた、を通さない。
GROUPS = [
    ("connect", ["connect", "disconnect", "focus_connection", "session_status",
                 "list_connections", "register_connection", "update_connection",
                 "mark_connection"]),
    ("look", ["list_directory", "stat", "read_file", "search", "read_log",
              "disk_usage", "process_list", "network_listen", "service_status", "services_overview",
              "runtime_versions"]),
    ("write", ["make_directory", "upload_file", "write_file", "rename_file", "remove_file"]),
    # `propose_operation` は**走らせる口ではありません**（2026-10-23）——
    # 人へ「これを足してよいか」と出すだけで、**書くのは画面**です。
    # それでも `cmds` に置きます: 人が読むときの関心は「コマンドの話」で同じだからです。
    ("cmds", ["list_readonly_commands", "run_readonly", "list_checks", "run_check", "propose_check", "list_operations",
              "run_operation", "approve_with_code", "propose_operation", "withdraw_proposal"]),
    # `use_saved_login` は**端末へ打つ口**なので、端末の束に置きます（AI は中身を読みません）。
    ("console", ["console_open", "console_type", "console_stop", "console_release", "read_stream",
                 "list_consoles", "read_console", "list_saved_logins", "use_saved_login"]),
    ("screen", ["show_view", "screen", "capture_window", "pending_status", "await_answer", "diagnostics"]),
    ("itself", ["about_sshboard", "ping"]),
]

TOOL = re.compile(r"#\[tool\((.*?)\)\]\s*(?:pub\s+)?(?:async\s+)?fn\s+(\w+)", re.S)
DESC = re.compile(r'description\s*=\s*"(.*)"', re.S)
# 1 文だけ出す。**全文は AI 向けで、人には長すぎます。**
SENTENCE = re.compile(r"(?<=[.!?]) ")
LIMIT = 160


def one_line(raw: str) -> str:
    text = re.sub(r"\\\s*\n\s*", "", raw).replace('\\"', '"')
    text = re.sub(r"\s+", " ", text).replace("**", "").strip()
    first = SENTENCE.split(text)[0]
    return first[:LIMIT].rstrip() + "…" if len(first) > LIMIT else first


def collect() -> dict[str, str]:
    found: dict[str, str] = {}
    for path in SOURCES:
        body = path.read_text(encoding="utf-8")
        for attr, name in TOOL.findall(body):
            described = DESC.search(attr)
            if not described:
                sys.exit(f"{name} に description がありません")
            found[name] = one_line(described.group(1))
    return found


def main() -> None:
    found = collect()
    classified = {name for _, names in GROUPS for name in names}

    missing = sorted(set(found) - classified)
    if missing:
        sys.exit(
            f"**分類されていない道具があります**: {missing}\n"
            f"tools/make-site-tools.py の GROUPS へ足してください"
        )
    gone = sorted(classified - set(found))
    if gone:
        sys.exit(f"**GROUPS に在るのにコードに無い道具**: {gone}")

    out = {
        "total": len(found),
        "groups": [
            {"key": key, "tools": [{"name": n, "line": found[n]} for n in names]}
            for key, names in GROUPS
        ],
    }
    target = ROOT / "site/tools.json"
    target.write_text(json.dumps(out, ensure_ascii=False, indent=1) + "\n", encoding="utf-8")
    print(f"{len(found)} 本を {target.relative_to(ROOT)} へ書きました")

    # **`llms.txt` の本数も、ここで埋める。**
    #
    # あそこは **AI がこの製品を読む入口**で、手で書くと**道具を増やした日に
    # そこだけ嘘になります。**ページ本体は JS が `tools.json` から読みますが、
    # `llms.txt` は素のテキストなので、生成のときに差し込みます。
    llms = ROOT / "site/llms.txt"
    text = llms.read_text(encoding="utf-8")
    filled = re.sub(r"(\{\{TOOL_COUNT\}\}|\b\d+) tools over MCP", f"{len(found)} tools over MCP", text)
    if filled == text and "tools over MCP" not in text:
        sys.exit("**`llms.txt` に本数を書く場所がありません。**"
                 "`N tools over MCP` の 1 行を残してください")
    llms.write_text(filled, encoding="utf-8")
    print(f"llms.txt の本数を {len(found)} にしました")


if __name__ == "__main__":
    main()
