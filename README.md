# sshboard

*English ／ [日本語](README.ja.md)*

Website: <https://meta-taro.github.io/sshboard/>

**You and your AI agent on one SSH session — looking at the same server, on the same
screen.**

You keep your own SFTP client and your own terminal. The agent works beside you — inside
a fence you drew — and **every single thing it does scrolls past in your window while it
happens.**

![The connection list, with a connection being edited](site/shots/en/connections.png)

> ⚠️ **This is alpha.** It is in use on production servers (investigating a failed
> certificate renewal, restarting pm2, and so on). Installers are published for Windows
> (x64 / ARM64) and macOS. Linux (x86_64) builds are new and **not yet confirmed on a real
> desktop** — see [Linux](#linux-x86_64).
> **Passing tests does not mean it works as a tool** — we shipped a build whose terminal
> displayed *not one byte* for three days (Issue #10).

**[⬇ Download](https://github.com/meta-taro/sshboard/releases/latest)** ·
[Direction](PRD.md) · [Every decision, with its reasoning](.claude/decisions.md)

---

## When you would reach for this

### "Renew the certificates on three hosts, today"

You have a terminal open per host and you are copying the same command into each,
watching for the one that fails. **sshboard opens one console per connection** —
or two on the same host, side by side — and the agent can read *all* of them while you
work. Not "the agent runs it for you": **the agent watches what you are doing and tells
you which pane went wrong.**

![One shared console; the tabs along the top are the open connections](site/shots/en/console.png)

### "Mail stopped arriving and I don't know where to look"

You ask the agent. It reads `/etc/postfix/main.cf`, checks the service, tails the log —
**over the same SSH session you are already on**, and you see each step as it happens.
It cannot run an arbitrary command to do it: **there is no `run_command(cmd)` tool.**

```
[Human] $ cd /var/www
[AI]    $ df -h
Filesystem      Size  Used Avail Use% Mounted on
/dev/vda1        50G   38G   10G  80% /
[AI]    read /etc/postfix/main.cf  (4.1 KB)
```

### "I want help, but not an agent loose on my server"

The agent may write **only** inside directories you listed, one connection at a time.
**The list starts empty, so it cannot write a single byte until you say where.**
Inside them it can also rename or delete one file at a time (setting a file aside as
`.bak`, say). Deleting directories, moving anything across the fence, chmod, restart,
package installs, sudo — **none of them exist for the agent.** You are not restricted anywhere.

![The two-pane file browser; the agent's writable directory is shown at the top](site/shots/en/files.png)

---

## Try it in five minutes

**Install the app**, then point your agent at it. There is nothing else to run — the MCP
server lives inside the app.

```sh
# 1. a throwaway SSH server on your own machine (needs Docker)
sh tools/test-server/up.sh
ssh-add tools/test-server/.key

# 2. the app
pnpm install
pnpm --filter desktop tauri dev
```

Register `127.0.0.1:2222`, user `probe`, connect, then press **Copy the MCP command** in
the window's title bar and paste it into your agent:

```sh
claude mcp add --scope user --transport http sshboard http://127.0.0.1:22022/mcp \
  --header "Authorization: Bearer <the token the button copied>"
```

Prebuilt installers are on the
[releases page](https://github.com/meta-taro/sshboard/releases/latest)
(Windows x64 / ARM64, one macOS build for both Apple Silicon and Intel, and — new — Linux x86_64 as an
AppImage and a `.deb`; see [Linux](#linux-x86_64)). **They are not code-signed**, so SmartScreen
and Gatekeeper will both stop you the first time.

---

## What you see while the agent works

**Every operation, yours and the agent's, lands in one band.** You do not have to ask what
it did.

![The activity band: one line per operation, with [AI] marking the agent's](site/shots/en/band.png)

**The band outlives the window.** The app keeps it on this computer, one file per day, for
14 days, and **Past band** in the menu reads any of those days back — so "what did the agent
do yesterday?" has an answer even if you closed the app. It holds who did what, with
connection names and paths; **no passwords and no command output.** Older days are removed.

When something fails, the same log the agent reads over MCP is on your screen — which
stage it reached, why it stopped, and what to do next. **It carries no hostnames, no
usernames and no secrets.**

## Why this exists

There are services still running on ordinary shared hosting and VPSes. Maintain one of
those *with* an AI agent and this happens every single time:

```
you : I want to fix this service's config
AI  : I can't see the server, so please tell me its state
you : (open a terminal, look, paste)
AI  : now show me that config file too
you : (open SFTP, download, paste)
```

**This tool exists to delete that round trip.**
The agent does not need to *operate* your server. **Letting it see is enough.**

## How you actually use it

**This is not a tool you drive by clicking buttons.** You talk to an AI agent in your
terminal, and the agent calls sshboard's built-in MCP server.

```
you → the AI agent in your terminal: "mail isn't arriving. look into it"
              │
              │  MCP (inside the app — no extra process)
              ▼
        sshboard  ── one SSH ──▶  server
              │     (sftp / exec)
              ▼
   an [AI] line scrolls past in sshboard's window
   ── you are just watching. what it read and what it typed is visible as it happens
```

```
[Human] $ cd /var/www
[AI]    $ df -h
Filesystem      Size  Used Avail Use% Mounted on
/dev/vda1        50G   38G   10G  80% /
[AI]    read /etc/postfix/main.cf  (4.1 KB)
```

**You are not restricted.** The two-pane file browser and the terminal tab work like any
other SFTP client and terminal. **Only the agent's side is fenced.**
Pick one file on the server side to rename it (in the same directory), change its permissions
(octal, e.g. `0750`), or delete it — deleting asks once more, because the server has no trash.
The agent cannot change permissions, even inside its write directories.
Uploads and downloads queue up below the file list, one at a time per connection, with
progress. Cancel one or all of them; a cancelled transfer leaves nothing half-written at the
destination or on your machine. Overwriting a file someone else owns writes it in place, so
its owner, group and mode stay as they were (that one cannot be cancelled once it starts).
When something fails, the reason is shown in the language of your screen; the original text
is kept under "Details".

### What the agent may call (Phase 1 — reading)

`list_connections` / `list_directory` / `stat` / `read_file` / `search` / `download` /
`disk_usage` / `process_list` / `service_status` / `services_overview` / `runtime_versions` / `read_log` /
`network_listen` / `run_readonly` (allowlist) / `list_checks` / `run_check` / `propose_check` (health checks)

**There is no `run_command(cmd)`.** One such tool does everything, and once you have it
the only thing standing between an agent and a destructive command is a promise not to
use it. **A promise is a runbook, not a gate.**

With `run_readonly` the agent may pass **only an id that a person wrote into
`readonly.toml`**. There is no argument slot. **The list ships empty — until you write
it, nothing runs at all.** Refusals show up in the window's activity band and are
recorded in `readonly-refused.log`. **Adding entries is a person's job.**

## The one success criterion

> **The agent stops saying "please tell me the state of the server."**

Not downloads, not stars. Whether the round trip disappeared during real maintenance.

## It will not modernise your setup

- This is not a tool for migrating your server somewhere else
- **Working with the setup you already have** is the point
- These services will still be here in ten years. Nothing exists today that brings AI
  development to them

## Shape

```
   ┌──────────┬──────────┐        ┌──────────┐
   │  files   │ terminal │        │   MCP    │
   │ two-pane │   tab    │        │          │
   └────┬─────┴────┬─────┘        └────┬─────┘
        └──────────┴───────┬───────────┘
                           ▼
              ┌────────────────────────┐
              │  Operation Engine      │  ← exactly one implementation lives here
              └───────────┬────────────┘
                          ▼
                    one SSH connection
                      (sftp / exec)
```

**We do not keep two SFTP implementations, and we never open an SSH session you cannot
see.** Being invisible is the single biggest danger here.

Whoever touched what flows into the same band. **Different surfaces, one record.**

```
[Human] $ cd /var/www
[AI]    $ df -h
Filesystem      Size  Used Avail Use% Mounted on
/dev/vda1        50G   38G   10G  80% /
[AI]    read /etc/postfix/main.cf  (4.1 KB)
```

## Phase 1 is read-only

**No writes at all.** Every intended use — incident triage, mail-config investigation,
writing up a proposal — is reading. That makes the risk close to zero, which means
**you can point it at a live production server on day one.**

### There is no `run_command(cmd)`

Put one arbitrary-command tool in place and it can do everything. **That is exactly why
it does not exist.**

- Hand it over and the only remaining defence against a destructive command is a promise
- **A promise is a runbook, not a gate**
- With an allowlist, dangerous commands are **not expressible**

#### What `readonly.toml` looks like (a person writes it)

```toml
version = 1

[[command]]
id = "uptime"          # the only value the agent may pass
run = "uptime"         # what actually runs. **exactly what a person wrote**
description = "how long it has been up"
```

**The product ships with zero entries.** Nobody has the list of what real maintenance
needs, and filling it in by guesswork gets it wrong. Refused calls pile up in
`readonly-refused.log` — **read that, and add only what was genuinely needed.**

**What this cannot verify:** whether the `run` you wrote is truly read-only. **The
product cannot know.** No machine can tell `uptime` from `rm -rf /` by inspection. What
this prevents is exactly one thing: **the agent composing a command string.**

**The human side (the GUI) is not restricted.** Use it as an ordinary SFTP client and
terminal. Only the agent's side is fenced.

## Health checks (`checks.toml`)

Group the things you look at **in the same order every time** — disk, memory, a service, a
listening port — into one check. Write it once; a person runs it from the menu (**Checks →
Run**) and an agent runs the same check with `run_check`.

- A step **only names an id from `readonly.toml`**. There is no field for a command line
- Criteria come in fixed shapes only: text present (`contains`) / absent (`absent`), a number
  `below` / `above` a limit
- Each step comes back **good, bad or unknown**. Something that could not be measured is never
  counted as good
- The run does not stop at the first bad step, and **the previous value sits beside the new one**
  (until the app quits)
- Every step shows on the band before it runs. **Checks the agent runs appear in the Checks
  dialog too**
- **The list ships empty.** A person writes it; the agent cannot
- The agent can **propose** a check with `propose_check`. Every step and criterion appears on screen,
  and only the person can save it (saving runs nothing)

A template lives in [`docs/checks.example.toml`](docs/checks.example.toml).

## State-changing operations (`operations.toml`)

> **The list ships empty.** Until you write this file, the agent can run nothing.

This is a **separate file** from the read allowlist (`readonly.toml`), so that write
operations never live in a file called `readonly`. Telling them apart by name is the
point. Put it next to `connections.toml`.

```toml
version = 1

[[operation]]
id = "restart-httpd"
run = "sudo systemctl restart httpd"
description = "restart Apache"
max_per_hour = 3
```

| field | what to write |
|---|---|
| `id` | **the only thing the agent may pass.** Short, readable |
| `run` | **what actually gets typed.** The agent cannot compose it |
| `description` | **shown on the approval dialog.** Words you will understand in six months |
| `max_per_hour` | hourly ceiling. **`0` is rejected** (there has to be a place it stops) |

### Passing a file (`{file}`)

Write `{file}` in `run` and the agent may pass **one path** with the id. It is accepted
only **under that connection's write directories** and is single-quoted before it is
typed, so it cannot add a second command. This is how the agent tries a batch it
uploaded and then installs it into cron **without anyone adding a new operation each time**:

```toml
[[operation]]
id = "try-php-batch"
run = "php {file} --dry-run"
description = "dry-run a batch the agent uploaded"
max_per_hour = 10
```

More in [`docs/operations.example.toml`](docs/operations.example.toml).

### Gates it passes through before running

1. **It is in the list a person wrote.** Unknown ids are refused, and the refusal is recorded
2. **It is under the hourly ceiling**
3. **A person approves it on screen.** The window shows **what would actually run**, and
   the agent's call **waits there (up to five minutes) until they press a button** — allowed,
   it runs in that same call; refused, the agent is told so and does not ask again
4. **You choose how long it lasts.** **[Allow until I take it away]** (the default
   button) stops asking for that operation on that connection — take it back from the
   menu, and **[Stop AI] takes every one of them back.** **[Allow once]** is one run
5. **A one-time approval expires after five minutes.** People press allow and the agent
   never calls back (the conversation moves on). **We do not leave those lying around**

**A person at the screen does not pass 3–5.** They are looking at it.
**The one exception is the `become = "ask"` password** — that is not approval, it is a
credential, and **the product cannot invent it.**

### Refused even if you write it down

**No setting enables these.** They are rejected even when present in `operations.toml`.

- The cage itself — `sudoers` / `visudo` / `authorized_keys`
- **Keys** — `.ssh` / `id_rsa` / `id_ed25519` / `id_ecdsa`
- **Where passwords live** — `/etc/shadow` / `/etc/gshadow`
- sshboard's own config — `connections.toml` / `readonly.toml` / `operations.toml` / `checks.toml`
- Users and roles — `useradd` / `usermod` / `userdel` / `groupadd`
- Destruction — `mkfs` / `fdisk` / `dd ` / `rm -rf`

**The agent cannot widen its own cage.** That is what this list is for.

## Operations that need root (`become`)

`operations.toml` decides **which commands may run**. **How privilege is obtained** is
written **per connection** (`connections.toml`).

```toml
[[connections]]
id = "..."
become = "sudoers"   # scope is cut on the server side (recommended)
# become = "ask"     # ask the person when it is needed. **never stored**
# omit it entirely   # do not elevate
```

| `become` | what sshboard types | password |
|---|---|---|
| omitted | exactly what you wrote in `run` | none |
| `sudoers` | `sudo -n …` | none (`sudoers.d` holds the scope) |
| `ask` | `sudo -S -p '' …` | **typed by a person, on screen, in the moment** |

**Only a `run` that starts with `sudo ` is touched.** Everything else is left byte for
byte. Choosing `ask` does not make non-`sudo` operations ask for a password.

### `sudoers` (recommended)

```
<user> ALL=(root) NOPASSWD: /usr/bin/systemctl restart httpd, /usr/bin/systemctl reload httpd
```

```sh
# always through visudo. get it wrong and nobody can sudo any more
sudo visudo -f /etc/sudoers.d/sshboard
sudo chmod 0440 /etc/sudoers.d/sshboard
```

**This is a gate the OS enforces**, not a promise the app makes. The scope is written in
`sudoers`, so **a person can audit it afterwards**, and **sshboard gains no secret.**

Check that it works:

```sh
sudo -n systemctl reload httpd    # passes with no password prompt → good
sudo -n systemctl restart nginx   # not listed → should be refused
```

**If the second one succeeds, your scope is too wide.**

### `ask` (when you cannot touch `sudoers`)

**Not being able to touch the server is a real situation** — rented, no rights, too many
machines. On a server where `sudo -n` answers "a password is required", the `sudoers`
route **was never open.** That is what `ask` is for.

A password field appears on the approval dialog and **a person types it there.**

- **Typed once, kept in memory** for that connection until you quit the app or press
  [Stop AI] — so an operation you allowed until revoked does not ask again.
  **Never written to disk**, not even to the OS credential store
- **Never on the command line.** It goes in over stdin, so it does not show up in `ps`
- **Never on screen and never in the log.** What appears is `$ sudo -S -p '' …` and no more
- **If sudo rejects it, it is dropped** and the field appears again — a wrong password is
  never fed to sudo twice, and the agent is told it was a wrong password
- **Refuse, and it is dropped there and then**

**Reading a log only root can read** works the same way:

```toml
[[operation]]
id = "read-letsencrypt-log"
run = "sudo tail -n 200 /var/log/letsencrypt/letsencrypt.log"
description = "find out why the certificate renewal failed"
max_per_hour = 6
```

**This does not apply to the read allowlist (`readonly.toml`).** If it did, **every read
would ask for a password.** Reads that need root belong in `operations.toml`.

Becoming root first with `su` is **not recommended** — **the scope disappears.** On servers
that only have `su -`, **use the console**: the person types `su -`, presses [Hand to the AI],
the agent carries on in the same shell, and hands it back with `console_release` **without
closing it**. The person can always take it back.

### What the product cannot guarantee

**Whether an operation really does only what it says, the product cannot verify.** What
runs is a string a person wrote. As with `readonly.toml`, **that is the part a person
has to read and confirm.** Which is why `sudoers` **makes the OS enforce it.**

### Approving while away from the screen (6 digits)

Talking to the agent remotely (for example Claude Code remote control) does not prove
anything by itself: **the agent reads that whole conversation and can type into it**, so a
"yes" or a passphrase shown there could come from the agent. sshboard therefore uses the
**6-digit code of an authenticator app on your phone** (TOTP, the same kind as two-factor login).

1. **Once, at the screen**: View → **Approve from away** → **Run an operation** → scan the QR
   with the app → type the 6 digits it shows. The seed goes to the OS credential store;
   **while the QR is on screen, sshboard refuses `capture_window`**, so the agent cannot
   photograph it. The entry appears in your app as `sshboard`.
2. **While away**: the agent asks you, in the conversation, for the current 6 digits, and
   passes them with `approve_with_code`. The agent does not hold the seed, so it cannot make
   a code itself.

Limits that do not change: **only operations you marked `remote = true` in
`operations.toml`** can be approved this way, never one that needs a password; each code
works once; nothing is approved when no question is waiting; five wrong codes in a row stop
it until you register again at the screen. Without any of this, **only a person at the
screen** can answer, and with nobody there the operation does not run.

**Adding a new operation while away uses a second, separate code.** A 6-digit code proves
that the person holding the phone answered just now. It cannot say *what* they answered. With
a single code, an agent could ask for "the code to run X" and spend it on registering
something else. A code cannot be tied to a text, so sshboard ties it to a **purpose**:

| Entry in your authenticator app | What its code does | What it cannot do |
|---|---|---|
| `sshboard` | approves one run of an operation marked `remote = true` | register anything |
| `sshboard-register` | adds the waiting draft to `operations.toml` (runs nothing) | approve a run |

- Set up the second entry the same way: View → **Approve from away** → **Register a new
  operation**. It is optional. **Without it, new operations can only be added at the
  screen**; an existing setup keeps approving runs exactly as before.
- When the agent sends a draft with `propose_operation`, **the tool result** carries the
  exact text that will be added to `operations.toml`. Open that result in the remote view
  and **read the text itself, not the agent's retelling**, then answer with the code from
  the `sshboard-register` entry.
- **You choose which entry to read.** When asked for 6 digits, check what they are for. If
  you are asked for the `sshboard-register` code, something new is about to be added.
- Each entry has its own seed, its own "used once" memory and its own count of wrong codes.
- The tool result also shows a 4-letter fingerprint of the draft. It helps notice a draft
  that changed after you read it, but the agent can read it too, so **it is not what
  protects registration** — the separate code is.
- An operation registered this way gets `remote = true`. **Registering runs nothing**:
  running it needs a code from the `sshboard` entry.
- Both kinds of approval from away are written to the activity band (and its kept history),
  including the command line that was registered, so you can **read what was added or
  approved once you are back at the screen**.

## Passwords (for you; the agent can use one, never read it)

The **Passwords** tab keeps your everyday logins — title, username, URL, note and password —
in the **OS credential store** (macOS Keychain / Windows Credential Manager / on Linux the desktop
keyring, over the Secret Service API). sshboard writes no encrypted file of its own. It has nothing to do with SSH connections.

- **You choose how it unlocks**: a master password (only an argon2id hash is stored), a 6-digit
  code from an authenticator app, biometrics (Touch ID / Windows Hello — Hello also accepts your
  PIN; not available on Linux), or any combination. Everything you choose is required each time. Biometrics alone is
  allowed, but the screen warns you first: if the reader stops working, there is no other way in.
- **Copying a password does not pass through the screen**: the app writes the clipboard itself
  and clears it after 30 seconds if it still holds that password. A password you choose to show
  hides itself after 30 seconds.
- It locks after five minutes without use, and when you press *Hide the screen*.
- If a login vanishes from the list (it can happen when another app that shares the same store
  saves at the same moment), **Unlock settings → Look for missing logins** finds it in the
  credential store and puts it back. Nothing is deleted.
- **The agent cannot see any of it.** No MCP tool returns a user name, URL, note or password,
  the agent cursor cannot press the tab, and while the tab is on screen `capture_window` returns
  it covered even when asked not to redact.
- **The agent can use a saved password without reading it.** `list_saved_logins` returns titles
  only. `use_saved_login` has sshboard type one entry's password into the console the agent is
  holding (or into the password box of a waiting operation), and tells the agent only that it was
  typed. **You confirm every single use** in a dialog that names the entry, the connection and the
  console and shows that console's last line; there is no standing approval, and a locked
  password manager is unlocked by you in that same dialog. If the remote echoes what was typed, it
  appears as `********` in what the agent reads and on screen. Each use is written to the activity
  band (which entry, where, approved at the screen or from away) and never the value.
- **From away** this needs a third code: View → **Approve from away** → **Use a saved password**
  adds the `sshboard-password` entry to your authenticator app. Run and register codes do not
  work for it. The agent first asks sshboard for **the sentence you must read** — which saved
  login goes into which console, and whether Enter is pressed — plus a 4-letter fingerprint.
  Open that tool result, read the sentence itself, and answer with the fingerprint and the code.
  If the agent changes anything after you read it, the fingerprint no longer matches and nothing
  is typed. It types into a console only, **only when that console's last line is a password
  prompt** (you cannot see the console from away, so sshboard checks), and **only while the
  password manager is still unlocked on the desk machine** — the code approves a use, it does
  not unlock anything.
- **Your answer belongs to the question you read.** Each dialog has a number; an answer pressed
  on a dialog that has since been replaced does nothing. A request you declined cannot be put up
  again for two minutes, and three declines in a row pause the tool for ten minutes or until you
  do something at the screen.
- A saved password used for an operation's password box is used for **that one run and not
  remembered** — the next operation that needs a password asks again.
- What this cannot stop: an agent that holds a console can make the remote side print what was
  typed in a changed form. Masking covers the text as typed; the check that matters is yours —
  confirm only when that console is really asking for the password.

The boundary is your OS login: unlocking is a gate inside the app, not encryption. The reasons are
in [docs/decisions.md](docs/decisions.md).

## What this will not do

| not doing | why |
|---|---|
| Let the agent write outside the fence | The person sets where it may write, per connection. Empty by default = not one byte |
| Give the agent arbitrary commands | An allowlist prevents it structurally |
| Give the agent sudo | Raising privileges happens only inside operations the person wrote in `operations.toml`; the password is typed by the person, kept in memory only until the app quits or [Stop AI], and never written to disk |
| Build our own key store | Delegate to the OS credential store and ssh-agent. What you do not hold, you need not guard |
| Embed an AI chat UI | The agent lives outside the app |
| Generate reports | If it can read, the agent writes the proposal. Nothing to add |
| Push you to migrate | Working with your existing setup is the point |

## Running it

**This is still alpha.** Before pointing it at a production server, **run it once against
the local test server.**

### Requirements

| | |
|---|---|
| OS | macOS / Windows / Linux x86_64 (new — see [Linux](#linux-x86_64)) |
| Rust | `rust-toolchain.toml` pins 1.98.0. `rustup` sorts it out |
| Node | 20 or newer |
| pnpm | `corepack enable` (**npm / yarn are not used**) |
| Docker | only if you want the local test server |

**Keeping your key in ssh-agent is recommended.** Then sshboard never receives a
passphrase at all.

### Linux (x86_64)

**New, and not yet confirmed on a real desktop.** CI builds it and runs the tests on Linux,
including the credential tests against a real keyring; nobody has yet used the packaged app on
a desktop. If something is off, an issue is what gets it fixed.

- **Two files.** An AppImage (`chmod +x`, then run it; if it will not start, your system may
  need `libfuse2`) and a `.deb` for Debian 12 / Ubuntu 22.04 or newer. Both are built on
  Ubuntu 22.04, so a system with glibc older than 2.35 cannot run them.
- **A keyring is required for anything that is saved.** Saved passwords and the Passwords tab go
  to the desktop keyring over the Secret Service API (GNOME Keyring, or KWallet with its Secret
  Service interface on). **If no keyring is running, saving is refused. Nothing is written to a
  file instead**, and there is no built-in fallback store. ssh-agent works as on macOS
  (`SSH_AUTH_SOCK`), and needs no keyring.
- **Not available on Linux:** unlocking with biometrics (the option is shown, disabled, with
  the reason), and photographing the real window through the OS — `capture_window` returns the
  page as the app draws it, which is also what it tries first on the other systems.
- **Copying a password** goes through the X11 clipboard (XWayland on a Wayland session).
- **Updates:** the AppImage replaces its own file. A `.deb` install is replaced through `dpkg`
  after the system asks for your password; if that is refused or unavailable, install the new
  `.deb` by hand.
- **Building from source** needs the Tauri packages first:

  ```sh
  sudo apt-get install -y build-essential pkg-config file patchelf \
    libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev \
    libxdo-dev libssl-dev libdbus-1-dev
  ```

### Start

```sh
pnpm install
pnpm --filter desktop tauri dev
```

### Tests

```sh
cargo test --workspace         # Rust
pnpm --filter desktop test     # frontend
pnpm --filter desktop check    # type check
pnpm --filter desktop test:layout   # the screen in real Chromium and WebKit
```

The screen tests include accessibility. Every view (light and dark, English and
Japanese) and the distribution page are checked against WCAG 2.2 A and AA with
axe-core: contrast, names for screen readers, and keyboard access to scrolling
lists. Every dialog is opened from the menu to check that the keyboard focus goes
inside, Tab stays inside, and Escape closes it.

The terminal draws its text on a canvas, so a screen reader (VoiceOver, NVDA) cannot
read it until you turn on **Read the terminal aloud** in the menu. It is off by default
because it slows the terminal down when a lot of output arrives.

Text can be made larger from the menu, up to **200%**. The screen tests check that the
text really grows and that no view breaks at 130% and 200% in three window sizes.

In Windows high contrast (forced colors), the chosen tab or toggle is painted in the
system's highlight colour, and the keyboard focus keeps a visible ring. The screen tests
turn forced colors on and check every view and every dialog for both.

### Local test server

**It does not touch your servers at all.** It creates a throwaway key and brings up one
machine in Docker.

```sh
sh tools/test-server/up.sh        # up
sh tools/test-server/up.sh down   # down
```

### Connecting an agent (MCP)

#### Recommended — the token is never written anywhere

```sh
# macOS
claude mcp add --scope user sshboard -- /Applications/sshboard.app/Contents/MacOS/sshboard --mcp-stdio-proxy

# Windows
claude mcp add --scope user sshboard -- "%LOCALAPPDATA%\\sshboard\\sshboard.exe" --mcp-stdio-proxy

# Linux (.deb; for the AppImage, put the path of the .AppImage file in its place)
claude mcp add --scope user sshboard -- /usr/bin/sshboard --mcp-stdio-proxy
```

**`--scope user` registers it for every folder.** Without it, Claude Code keeps it only for the folder
you typed the command in — open Claude Code anywhere else and sshboard **does not even appear in `/mcp`**.

**This way the token is left nowhere** (Issue #2). Started with `--mcp-stdio-proxy`,
sshboard **runs as a relay with no window.** It reads the token itself and passes it to
the running app.

- **The token appears neither in `~/.claude.json` nor in your shell history**
- Move the port (`SSHBOARD_MCP_PORT`) and **you do not have to re-register**
- **If the app is not running, the relay starts it** (in the background) and waits for it
  to come up. You do not have to open sshboard before your agent

**Only the app opens SSH connections.** The relay holds no engine and no band.
**It adds not one invisible SSH session** (prohibition 3).

#### Straight over HTTP

The **"Copy the MCP registration command" button** at the top right of the window copies
a single line, token included.

```sh
claude mcp add --scope user --transport http sshboard http://127.0.0.1:22022/mcp \
  --header "Authorization: Bearer <token>"
```

**`--transport http` is required.** The path is `/mcp` and the token goes in
`Authorization: Bearer`.

**The port is fixed at `22022`** (D33), and the token is reused, so **you register once.**
Restarting keeps the same URL.

> ⚠️ **`claude mcp add` leaves the token in `~/.claude.json` in plain text.**
> It is a loopback handle rather than a key, but **whoever holds it can read the servers
> you are connected to.** Remember `claude mcp remove sshboard` when you are done.

`.mcp.json` works too (**also plain text on disk**):

```json
{
  "mcpServers": {
    "sshboard": {
      "type": "http",
      "url": "http://127.0.0.1:22022/mcp",
      "headers": { "Authorization": "Bearer <copy it from the MCP button>" }
    }
  }
}
```

> If the port is taken, **it does not quietly move somewhere else.**
> The window says "failed to start (port 22022)".
> Set `SSHBOARD_MCP_PORT` to move it.

#### Wake the agent when the person answers (Claude Code channels)

When the person answers a passphrase, host key, console permission or operation approval on screen,
sshboard pushes that fact to the agent's session. **Even if the agent ended its turn instead of
waiting, it wakes up and carries on** — nobody has to tell it "I pressed it".

This uses Claude Code's **channels** (a research preview). Start Claude Code with:

```bash
claude --dangerously-load-development-channels server:sshboard
```

Started without it, Claude Code silently drops the notice (`await_answer` still works as before).
The notice says **only which kind of question was answered** — never where the connection points.
In Team / Enterprise organisations an admin has to enable channels first.

### Updates

**When a new version exists, the window tells you at startup** (D34).

**It never replaces itself quietly.** Downloading, installing and restarting are all
things a person presses. This tool handles SSH keys, so it does not rewrite itself
without being asked.

The update itself is **signed with minisign, and Tauri always verifies it.** That is
**separate from code signing** (D12 — whether the OS shows a warning); what is
guaranteed here is that the update came from us.

### Things to know during alpha

- **It is not code-signed.** Whether Windows stops you **depends on how you fetched it**
  (Issue #3, measured):
  - **Downloaded in a browser, double-clicked** → SmartScreen stops you
  - **`gh run download` / CI / a script** → **it does not.**
    No Mark of the Web, so SmartScreen's reputation check has nothing to trigger on
  - macOS Gatekeeper is untested
- **The agent may write only under directories a person listed for that connection.**
  **The list is empty by default — not one byte.** The check is made on where a path
  really lands: the agent cannot write, rename or delete through a symbolic link that
  leads out of those directories, and it cannot write onto a symbolic link at all.
  The connection screen can list the symbolic links inside those directories and where
  each one leads (it runs one capped `find` when you press the button), so you can see
  them before the agent is refused.
  What is done about a name being swapped on the server right after that check, and the
  narrow windows that remain, are listed in [`docs/decisions.md`](docs/decisions.md)
- **The agent cannot upload your local secrets.** `upload_file` refuses anything under
  `~/.ssh` or sshboard's own settings directory, and any file that reads like a private key.
  You can still upload those yourself from the file browser
- **The agent does not close a connection on its own.** Opening it may have cost you a
  password or an approval, so sshboard tells the agent to leave it open when its work is
  done and to disconnect only when you ask
- **The `run_readonly` allowlist is empty by default** too. Nothing runs until a person
  writes `readonly.toml`. The purpose-built tools (`disk_usage` and friends) work without it
- **The terminal is shared between you and the agent.** While the agent holds it your
  input is locked out, and **[Stop] always works**. The agent can hold one console per
  connection, so it can work on two servers side by side — each in its own tab
- **Installers are attached to each Release** (D32).
  Windows gets `.msi` and an NSIS `-setup.exe`, macOS gets a `.dmg`,
  Linux (x86_64) gets an `.AppImage` and a `.deb`.
  **They are unsigned, so Windows shows SmartScreen and macOS shows Gatekeeper.**
  **If a warning stopped you and you did not know what to do, please open an issue** —
  that is what decides whether we buy a certificate (D12)

## Stack

| | |
|---|---|
| Shell | Tauri 2 (Windows / macOS / Linux) |
| Core | Rust |
| UI | SvelteKit + xterm.js (**we do not write our own ANSI parser**) |
| SSH | **`russh` + `russh-sftp`** (both tried against 9 real machines before deciding — D6) |
| MCP | **Inside the app** (not a separate binary, not a separate build) |
| Credentials | OS credential store + ssh-agent |

## Licence

MIT

## Development rules

This repository follows a baseline set of rules for AI-agent development. See
[`.claude/rules/product-baseline.md`](.claude/rules/product-baseline.md) and
[`CLAUDE.md`](CLAUDE.md).

- The AI commits, a human pushes (no pushing without human review)
- Tests are never deferred and never deleted
- **This is a public repository.** No server hostnames, IPs, usernames, personal names or
  personal email addresses in code, docs, commit history or screenshots
