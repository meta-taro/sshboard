# Search terms sshboard should be found by

People who need sshboard usually do not know its name yet. This is the list of things they
type into a search box, in English and Japanese, and what on the site answers each one.
It is the yardstick for page titles, descriptions and headings: if a query here has no page
that answers it, either the page is missing or the words on it are not the words people use.

Kept by hand. When the search numbers show a query people really use that is not here, add it.

## What sets sshboard apart (the two points every page should be able to say)

1. **The agent has no "run any command" tool.** It reads with purpose-built tools, runs only
   commands a person listed by id, and writes only inside directories a person listed —
   empty by default. Most SSH tools for AI agents hand the agent a shell.
2. **One SSH session, on the screen you are watching.** The agent does not open a hidden
   connection; everything it does scrolls past in your window as it happens, and you can stop
   it and take the terminal back at any moment.

## English

| Query | Answered by |
|---|---|
| ssh mcp server | Top page, "What is sshboard?" |
| mcp server for ssh with permissions | Top page, the fence and the allow lists |
| let claude code access my server safely | `cases/fence.html` |
| give ai agent ssh access without full shell | Top page, "Can the agent run any command it likes?" |
| ai agent restrict write directory server | `cases/fence.html` |
| claude code ssh remote server | Top page, connecting an agent |
| ssh client with ai agent | Top page |
| watch what ai agent does on server | Top page, the band |
| approve ai agent commands before they run | Top page, operations and proposals |
| sftp client with mcp | Top page, the file panes |
| renew certificates on several servers | `cases/certificates.html` |
| server mail stopped arriving where to look | `cases/mail.html` |
| shared terminal human and ai | Top page, the shared terminal |

## 日本語

| 問い | 答えるページ |
|---|---|
| SSH MCP サーバー | 表紙（What is sshboard?） |
| Claude Code サーバー 安全に触らせる | `cases/fence.html` |
| AI エージェント SSH 権限 制限 | 表紙（許可リストと書き込みの囲い） |
| AI に サーバー 操作させる 承認 | 表紙（操作の提案と承認） |
| AI エージェント 書き込み ディレクトリ 制限 | `cases/fence.html` |
| SSH クライアント AI 連携 | 表紙 |
| AI が サーバーで 何をしたか 見る | 表紙（帯） |
| SFTP クライアント MCP | 表紙（ファイルの面） |
| 複数サーバー 証明書 更新 | `cases/certificates.html` |
| メールが届かない サーバー 調べ方 | `cases/mail.html` |

The site has one URL per page and switches language in the browser, so search engines index
the English text. The Japanese queries are here so the gap is visible: see
"Not done yet" below.

## Not done yet

- **Japanese pages with their own URLs** (and `hreflang` ja / en / x-default between them).
  Today the language switch happens in the browser, so there is no Japanese URL to point to.
  Making one is a decision about how the site is built, not a tag to add.
