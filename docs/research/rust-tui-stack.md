# Rust TUI stack: what ratatui/crossterm supports for masked secrets, search, clipboard

Research for [#4](https://github.com/jenujari/ai-hands-on-workspace/issues/4) (map: [#1](https://github.com/jenujari/ai-hands-on-workspace/issues/1)).

**Scope of the question.** A long-running ratatui TUI that holds a derived key in memory while open, plus one-shot CLI calls that prompt for the master password every time. Targets: Linux glibc, Linux musl (static), macOS. Threat model in force is a stolen `.db` file plus offline brute force; malware on an unlocked device and shoulder-surfing are explicitly *not* design drivers, but secrets must not leak into scrollback or shell history by accident.

**Versions checked** (August 2026): ratatui 0.30.x, crossterm 0.29.0, arboard 3.6.1, tui-tree-widget 0.24.0, rpassword 7.5, tui-textarea / ratatui-textarea, dialoguer + console. Every claim below cites a primary source (crate docs, crate repo source, ratatui's own site, or man7/rustdoc).

---

## 1. Straightforward

### 1.1 Masked rendering of a secret value — **native**

ratatui ships `ratatui::text::Masked`, a wrapper around a string that renders as a repeated mask character. It converts into `Text`, and its `Display` impl is the *masked* form, not the plaintext.

```rust
let password = Masked::new("12345", 'x');
Text::from(password).render(buffer.area, &mut buffer);
// buffer == ["xxxxx"]
```

Source: <https://docs.rs/ratatui/latest/ratatui/text/struct.Masked.html>

Reveal-on-demand is therefore a one-line branch at render time: render `Masked::new(&secret, '•')` or render `&secret`. No custom widget is needed for the display side.

### 1.2 Masked *editing* field — **third-party, already solved**

`tui-textarea` (and the `ratatui-textarea` fork maintained under the ratatui org) has first-class masking: `set_mask_char('*')` — *"Specify a character masking the text. All characters in the textarea will be replaced by this character."* — with `mask_char()` and `clear_mask_char()`. Masking affects rendering only; the underlying buffer keeps the real text.

Sources: <https://docs.rs/tui-textarea/latest/tui_textarea/struct.TextArea.html#method.set_mask_char>, <https://ratatui.rs/showcase/third-party-widgets/>

### 1.3 Non-echoing password prompt for the CLI — **rpassword, and it does the right thing by default**

On Unix, rpassword does *not* read stdin by default. Its default input and output targets are both the controlling terminal:

```rust
// rpassword/src/unix.rs
pub(crate) const DEFAULT_INPUT_PATH: &str = "/dev/tty";
pub(crate) const DEFAULT_OUTPUT_PATH: &str = "/dev/tty";
```

and echo is suppressed by clearing the relevant termios local flags on that fd:

```rust
term.c_lflag &= !(ECHO | ICANON | ECHONL | ISIG);
term.c_cc[VMIN] = 1;
term.c_cc[VTIME] = 0;
```

Sources: <https://raw.githubusercontent.com/conradkleinespel/rpassword/master/src/unix.rs>, <https://docs.rs/rpassword/latest/rpassword/> (`read_password` — *"Reads a password from the TTY"*; `prompt_password` — *"Prompts on the TTY and then reads a password from TTY"*)

Three consequences, all good for us:

- The **prompt text goes to `/dev/tty`, not stdout**, so `pwtool get github | xclip` or `> file` stays clean; the prompt still appears on the user's screen.
- The typed password is **never echoed**, so it cannot land in scrollback.
- Because it is read from the tty and not from argv, it never enters shell history.

`ConfigBuilder` exists for the non-default cases (`input_reader`, `input_data`, `output_discard`, `password_feedback_mask`), which is what tests should use. Source: <https://raw.githubusercontent.com/conradkleinespel/rpassword/master/src/config.rs>

### 1.4 Keeping the TUI out of scrollback — **native, via alternate screen**

crossterm's alternate screen *"has the exact dimensions of the terminal window, without any scroll-back area"*, and on leaving it *"the main screen will stay intact and will have the original data as we performed all operations on the alternative screen."* Everything the TUI draws — including a revealed secret — is discarded when the app exits.

Source: <https://docs.rs/crossterm/latest/crossterm/terminal/index.html>

`ratatui::init()` enters the alternate screen and enables raw mode for you. Source: <https://docs.rs/ratatui/latest/ratatui/fn.init.html>

### 1.5 Terminal restore on panic — **native since ratatui 0.28/0.30**

`ratatui::init()` *"installs [a panic hook] that restores the terminal before panicking"*, and `ratatui::restore()` *"restores the terminal to its original state ... disables raw mode ... exits the alternate screen buffer. If either of these steps fail, the error is printed to stderr and ignored."* ratatui 0.30 additionally offers `ratatui::run()`, which wraps `init()`/`restore()` around a closure.

Sources: <https://docs.rs/ratatui/latest/ratatui/fn.init.html>, <https://docs.rs/ratatui/latest/ratatui/fn.restore.html>, <https://ratatui.rs/highlights/v030/>

The hand-rolled version is documented in ratatui's own recipe: take the existing hook with `take_hook()`, install a new one that restores the terminal *before* calling the original hook, and avoid panicking inside the restoration path. Source: <https://ratatui.rs/recipes/apps/panic-hooks/>

Panic hooks also run under `panic = "abort"`: *"The panic hook is invoked when a thread panics, but before the panic runtime is invoked. As such, the hook will run with both the aborting and unwinding runtimes."* — so a static musl release profile with `panic = "abort"` still restores the terminal. Source: <https://doc.rust-lang.org/std/panic/fn.set_hook.html>

### 1.6 Flat list navigation — **native and stateful**

`List` is a `StatefulWidget` driven by `ListState`, which owns both the selected index and the scroll offset. Native methods: `select`, `select_next`, `select_previous`, `select_first`, `select_last`, `scroll_down_by`/`scroll_up_by`, `selected()`, `offset()`. `List` itself offers `highlight_symbol`, `highlight_style`, `repeat_highlight_symbol` and `scroll_padding` (*"sets the number of items around the currently selected item that should be kept visible"*).

Sources: <https://docs.rs/ratatui/latest/ratatui/widgets/struct.List.html>, <https://docs.rs/ratatui/latest/ratatui/widgets/struct.ListState.html>

### 1.7 Tree navigation for the folder hierarchy — **third-party, mature, but not in ratatui**

ratatui has **no tree widget**. `tui-tree-widget` (EdJoPaTo, v0.24.0, June 2026) is the one the ratatui showcase and awesome-ratatui both point at. It provides `Tree` / `TreeItem` / `TreeState<Identifier>` with: `selected()`, `select(Vec<Identifier>)`, `open`/`close`/`toggle`/`toggle_selected`, `opened()`, `key_up`/`key_down`/`key_left`/`key_right` (left closes or ascends, right expands), `select_first`/`select_last`/`select_relative`, `scroll_up`/`scroll_down`/`scroll_selected_into_view`, `click_at(Position)`, `flatten()`, `rendered_at(Position)`.

Sources: <https://ratatui.rs/showcase/third-party-widgets/>, <https://docs.rs/tui-tree-widget/latest/tui_tree_widget/>, <https://docs.rs/tui-tree-widget/latest/tui_tree_widget/struct.TreeState.html>, <https://github.com/ratatui/awesome-ratatui>

### 1.8 A non-busy event loop and an idle clock — **native primitive**

`crossterm::event::poll(Duration)` *"Returns `Ok(true)` if an Event is available otherwise it returns `Ok(false)`"*, and `Ok(true)` guarantees a subsequent `read()` will not block. A poll timeout gives you a periodic tick with no busy-wait — the base for both idle detection and a clipboard-clear timer.

Source: <https://docs.rs/crossterm/latest/crossterm/event/fn.poll.html>

### 1.9 Clipboard crate selection — **arboard, and it is the maintained one**

`arboard` (v3.6.1) is maintained by 1Password as the successor to the unmaintained `rust-clipboard`; dual MIT/Apache-2.0. It covers Linux (X11 + optional Wayland), macOS and Windows.

Sources: <https://github.com/1Password/arboard>, <https://raw.githubusercontent.com/1Password/arboard/master/Cargo.toml>

Relevant for the **static musl target**: the Linux X11 path uses `x11rb`'s pure-Rust `RustConnection::connect(None)` — no `libX11` linkage. Wayland support is an opt-in feature that pulls `wl-clipboard-rs`.

Sources: <https://raw.githubusercontent.com/1Password/arboard/master/src/platform/linux/x11.rs>, <https://raw.githubusercontent.com/1Password/arboard/master/Cargo.toml>

arboard also has a purpose-built knob for password managers: `SetExtLinux::exclude_from_history()`, which *"prevents the data from being stored in clipboard managers' histories"* by adding the `x-kde-passwordManagerHint` MIME type.

Source: <https://docs.rs/arboard/latest/arboard/trait.SetExtLinux.html>

---

## 2. Needs custom work

### 2.1 Reveal-on-demand *policy* — all of it

`Masked` is a renderer, not a state machine. Everything around it is ours:

- which field is currently revealed, and re-masking on blur / navigation / redraw;
- an auto-re-mask timer (drive it off the `poll` timeout tick, §1.8);
- partial reveal (e.g. last 4 characters) — `Masked` takes a single mask char and masks *every* character (`value()` — *"the underlying string, with all characters masked"*), so partial reveal means slicing the string and composing two `Span`s yourself.

Source: <https://docs.rs/ratatui/latest/ratatui/text/struct.Masked.html>

### 2.2 Incremental search — no part of it exists in ratatui

There is no search, filter, or fuzzy-match facility anywhere in ratatui, and none in `tui-tree-widget`. What has to be hand-rolled:

- **The matcher.** awesome-ratatui lists fuzzy finders as applications (`television`, `matchmaker`), not as embeddable widgets. The realistic options are `nucleo` / `fuzzy-matcher` as a library, or — since the map already decided folder names, entry names and usernames stay **plaintext** so SQL can index them — a SQL `LIKE`/FTS query straight against SQLite. The second option is strictly cheaper and matches the decided architecture.
  Source: <https://github.com/ratatui/awesome-ratatui>
- **The search input box.** ratatui has no text input widget. Either hand-roll one line of editing (cursor, backspace, unicode width) or take `tui-textarea` / `ratatui-textarea` / `tui-input`.
  Source: <https://ratatui.rs/showcase/third-party-widgets/>
- **Selection re-mapping under a changing item set.** `ListState` is *index*-based (`selected() -> Option<usize>`, `offset() -> usize`). Rebuilding the filtered item vector on every keystroke invalidates the index, so keeping the highlight on "the same entry" across keystrokes is application logic.
  Source: <https://docs.rs/ratatui/latest/ratatui/widgets/struct.ListState.html>
- **Filtering a *tree* is harder than filtering a list.** `TreeState` is keyed by identifier *paths* (`Vec<Identifier>`), and `TreeItem::new` *"errors when there are duplicate identifiers in the children."* Filtering therefore means either rebuilding the whole `TreeItem` forest per keystroke and auto-`open()`ing every ancestor of every match, or switching the pane to a flat result list while a query is active. The second is markedly simpler and is the recommended shape.
  Sources: <https://docs.rs/tui-tree-widget/latest/tui_tree_widget/struct.TreeState.html>, <https://docs.rs/tui-tree-widget/latest/tui_tree_widget/struct.TreeItem.html>

### 2.3 Ctrl-Z suspend/resume — must be implemented by hand

crossterm's raw mode calls `cfmakeraw`:

```rust
fn raw_terminal_attr(termios: &mut Termios) {
    unsafe { cfmakeraw(termios) }
}
```

and `cfmakeraw()` sets `termios_p->c_lflag &= ~(ECHO | ECHONL | ICANON | ISIG | IEXTEN);`. With `ISIG` cleared, the terminal driver no longer *"generate[s] the corresponding signal"* for INTR/QUIT/**SUSP**. ratatui states the same at the concept level: in raw mode *"special character processing (e.g., `CTRL-C` or `SIGINT`) are disabled"*.

Sources: <https://raw.githubusercontent.com/crossterm-rs/crossterm/master/src/terminal/sys/unix.rs>, <https://man7.org/linux/man-pages/man3/termios.3.html>, <https://ratatui.rs/concepts/backends/raw-mode/>

So **Ctrl-Z arrives as an ordinary key event** (`KeyCode::Char('z')` + `KeyModifiers::CONTROL`) and the whole suspend dance is ours. ratatui's own recipe shows the shape, using `signal-hook`:

```rust
pub fn suspend(&mut self) -> Result<()> {
  self.exit()?;                       // leave alt screen, disable raw mode, show cursor
  #[cfg(not(windows))]
  signal_hook::low_level::raise(signal_hook::consts::signal::SIGTSTP)?;
  Ok(())
}
pub fn resume(&mut self) -> Result<()> { self.enter() }
```

Source: <https://ratatui.rs/recipes/apps/terminal-and-event-handler/>

Note the ordering constraint: the terminal must be restored *before* raising SIGTSTP, and re-entered on resume, otherwise the user's shell comes back in raw mode.

### 2.4 Idle detection and auto-lock

Nothing native. Build it from `poll(timeout)` (§1.8) plus an `Instant` of the last input event. Two optional signals that must be explicitly enabled:

- `Event::FocusGained` / `Event::FocusLost` — *"Mouse and focus events are not enabled by default. You have to enable them with the `EnableMouseCapture` / `EnableFocusChange` command."* Useful if we want lock-on-unfocus.
- `Event::Paste` — *"Only emitted if bracketed paste has been enabled"* (`EnableBracketedPaste`).

Source: <https://docs.rs/crossterm/latest/crossterm/event/index.html>, <https://docs.rs/crossterm/latest/crossterm/event/enum.Event.html>

### 2.5 Clipboard lifetime management

On Linux the copying process *is* the clipboard server, so "set text and move on" is not sufficient — see §3.6. Deciding between "hold a long-lived `Clipboard` in app state", "`Set::wait()` on a background thread", and "`wait_until(deadline)` for an auto-expiring copy" is a design decision, and the auto-clear-after-N-seconds behaviour must be written by hand on top of it.

Source: <https://docs.rs/arboard/latest/arboard/trait.SetExtLinux.html>

### 2.6 The SSH fallback path

arboard talks to the display server of the machine **where the process runs**. There is no built-in remote path. If we want "copy from a TUI running on a remote box into the laptop's clipboard", that is OSC 52, and crossterm 0.29 has it: `clipboard::CopyToClipboard`, *"uses OSC control sequence `Pr = 5 2`"*:

```rust
execute!(std::io::stdout(), CopyToClipboard::to_clipboard_from("foo"));
```

with the documented caveat: *"This only works if it is enabled on the user's terminal emulator. If a terminal multiplexer is used, the multiplexer must support it, too."* crossterm ships a per-terminal compatibility table (xterm, Konsole, foot and tmux support it; Alacritty, WezTerm and Kitty are partial).

Sources: <https://docs.rs/crossterm/latest/crossterm/clipboard/index.html>, <https://docs.rs/crossterm/latest/crossterm/clipboard/struct.CopyToClipboard.html>

Detecting which path to use (`SSH_CONNECTION` set? `DISPLAY`/`WAYLAND_DISPLAY` absent? arboard returned an error?) and falling back is our code. Worth noting for the threat model: OSC 52 puts the secret in the terminal's byte stream — fine here (the wire is SSH-encrypted and shoulder-surfing is out of scope), but it means a terminal that logs its output would capture it.

---

## 3. Constraints the TUI interaction design must respect

**3.1 The master password must never be a CLI argument, and never a stdin default.**
`/proc/pid/cmdline` *"holds the complete command line for the process"* and is readable by other processes; argv also lands in shell history. Since rpassword already reads from `/dev/tty` by default, the correct rule is: **prompt only**, no `--password` flag, no env-var override for the master password.
Source: <https://man7.org/linux/man-pages/man5/proc_pid_cmdline.5.html>

**3.2 `/dev/tty` is the CLI's input channel — decide the non-TTY policy explicitly.**
rpassword opens `/dev/tty` with `OpenOptions::new().read(true).open(path)?`. In an environment with no controlling terminal (cron, CI, `setsid`, some container `exec` shapes) that open **fails with an error** — which is the desired loud failure. But it also means `echo "$PW" | pwtool get x` **does not work** unless we explicitly build a `Config` with `input_reader`/`input_data`. Pick one and document it; do not let it be an accident.
Source: <https://raw.githubusercontent.com/conradkleinespel/rpassword/master/src/unix.rs>, <https://raw.githubusercontent.com/conradkleinespel/rpassword/master/src/config.rs>

Also relevant: rpassword's non-tty branch is guarded (`if self.input_is_tty { ... tcsetattr ... }`), i.e. when input is a plain pipe it simply reads it with no termios manipulation. There is no echo to suppress in that case, but there is also no protection.

**3.3 If dialoguer is used instead of rpassword, add an explicit TTY check.**
dialoguer's `Password` renders on stderr and supports `with_confirmation(...)`, which is attractive for the "set new master password" flow. But it sits on `console::Term`, whose `read_line` and `read_secure_line` both begin with:

```rust
if !self.is_tty {
    return Ok("".into());
}
```

That is: **a non-interactive invocation silently yields an empty password instead of an error.** For a password manager that is a real footgun (empty master password → KDF over an empty string → confusing failure or, worse, a store created under an empty password). If dialoguer is chosen, gate it behind an explicit `Term::is_term()` check and fail hard. rpassword's fail-on-open behaviour is safer by default.
Sources: <https://docs.rs/dialoguer/latest/dialoguer/struct.Password.html>, <https://raw.githubusercontent.com/console-rs/console/master/src/term.rs>, <https://docs.rs/console/latest/console/struct.Term.html>

**3.4 The TUI must live entirely in the alternate screen, and must never `println!` a secret.**
Anything written to the main screen enters scrollback and survives the process. Raw mode already forbids `println!` for rendering reasons (*"newline characters stop being automatically processed"*), but the security rule is stronger: no secret ever goes to the main screen, including in error messages and including the panic path. Note that the ratatui panic hook restores the terminal *before* the default hook prints — so a panic payload that contains a secret would be printed to the restored main screen and into scrollback. **Never put secret material in a panic message, `unwrap` expectation, or `Debug` impl.**
Sources: <https://docs.rs/crossterm/latest/crossterm/terminal/index.html>, <https://ratatui.rs/recipes/apps/panic-hooks/>

**3.5 Raw mode makes the app responsible for Ctrl-C and Ctrl-Z, and suspension leaves the key resident.**
Because `ISIG` is cleared, the process cannot be interrupted or suspended by the terminal driver — the app decides. And when we *do* implement Ctrl-Z (§2.3), the process is merely stopped: the derived key stays in memory for as long as the job sits in the background, and the idle timer does not advance while the process is stopped. Two design decisions fall out:
- Whether resuming from SIGTSTP re-prompts for the master password (recommended default: yes, or at least treat suspension as an idle event).
- The idle/auto-lock check must be **wall-clock based** (`Instant::elapsed()` compared against a deadline), never a count of loop ticks — a suspended or SIGSTOP'd TUI produces no ticks and would never auto-lock.
Sources: <https://man7.org/linux/man-pages/man3/termios.3.html>, <https://ratatui.rs/recipes/apps/terminal-and-event-handler/>

**3.6 Clipboard delivery on Linux is not fire-and-forget — "copy, then quit" is a broken flow.**
arboard's README: *"X11 and Wayland put the responsibility for answering paste requests and serving data on the application which originally copied it onto the clipboard"* and *"Nothing you copy to the clipboard is sent anywhere to start. It stays inside `arboard` until something else on the system requests it."* The `SetExtLinux::wait()` docs are blunter: *"when that process exits the contents of the clipboard will effectively be cleared since there is no longer anyone around to serve requests for it."*

For this app that means:
- The **one-shot CLI** `copy` subcommand cannot simply `set_text()` and return; it must `wait()` / `wait_until(deadline)` (i.e. block or daemonize) or the paste will fail. arboard ships a `daemonize.rs` example for exactly this.
- The **TUI** is the easy case: it must hold the `Clipboard` in long-lived app state for the lifetime of the session (*"for long-running applications ... store the `Clipboard` object in some long-lived data structure"*), and quitting the TUI can legitimately wipe the clipboard — which is arguably a feature, but must be a *stated* behaviour, not a surprise.
- Whether a clipboard manager is running changes the observed behaviour (it may snapshot the value and keep it after we exit) — so use `exclude_from_history()` (§1.9) to opt out of that snapshotting where supported.
Sources: <https://github.com/1Password/arboard>, <https://docs.rs/arboard/latest/arboard/trait.SetExtLinux.html>

**3.7 Wayland is opt-in and compositor-dependent; backend selection is by environment variable.**
Wayland support is behind the `wayland-data-control` feature and is off by default because *"it relies on the data-control protocol extension(s), which _are not_ supported by all Wayland compositors."* arboard picks the backend at runtime:

```rust
if std::env::var_os("WAYLAND_DISPLAY").is_some() {
    match wayland::Clipboard::new() { Ok(c) => return Ok(Self::WlDataControl(c)),
        Err(e) => warn!("... Falling back to the X11 clipboard protocol ...") }
}
Ok(Self::X11(x11::Clipboard::new()?))
```

So on a Wayland session built **without** the feature, we silently go through XWayland's X11 clipboard, which may not interoperate with native Wayland clients. Ship Linux builds with `wayland-data-control` enabled, and expect a documented degradation on compositors lacking `wlr-data-control` (notably GNOME/Mutter historically). Also note `Error::ClipboardNotSupported` is documented for *"using the Primary clipboard with an older Wayland compositor"* and *"using the Secondary clipboard on Wayland"* — stick to the standard Clipboard selection.
Sources: <https://raw.githubusercontent.com/1Password/arboard/master/src/platform/linux/mod.rs>, <https://github.com/1Password/arboard>, <https://docs.rs/arboard/latest/arboard/enum.Error.html>

**3.8 Over SSH, arboard targets the *remote* machine and usually fails outright.**
With no `DISPLAY`/`WAYLAND_DISPLAY`, `x11rb`'s `RustConnection::connect(None)` fails and arboard surfaces `Error::unknown("X11 server connection timed out because it was unreachable")`. With X11 forwarding it "works" but copies into the forwarded X server, which is a confusing half-success. The clipboard feature must therefore:
- degrade gracefully rather than panic when `Clipboard::new()` fails, and
- offer the OSC 52 path (§2.6) as the remote option, with the terminal-support caveat surfaced to the user rather than assumed.
Sources: <https://raw.githubusercontent.com/1Password/arboard/master/src/platform/linux/x11.rs>, <https://docs.rs/crossterm/latest/crossterm/clipboard/struct.CopyToClipboard.html>

**3.9 macOS clipboard can be unavailable, and the failure is a documented one.**
arboard's macOS backend calls `generalPasteboard` and handles NULL:

```rust
// However, in some edge cases, like running under launchd (in some
// modes) as a daemon, the clipboard object may be unavailable, and
// then `generalPasteboard` will return NULL even though it's
// documented not to.
...
} else { Err(Error::ClipboardNotSupported) }
```

Same rule as 3.8: handle `ClipboardNotSupported` on macOS, do not assume a clipboard exists. (Note that unlike X11/Wayland, macOS's pasteboard is served by a system process, so the "copy then quit" flow that breaks on Linux does work on macOS — the CLI's behaviour is therefore *platform-dependent* and must be documented as such.)
Source: <https://raw.githubusercontent.com/1Password/arboard/master/src/platform/osx.rs>

**3.10 The folder model needs a stable unique identifier per node.**
`tui-tree-widget` requires `Identifier: Clone + PartialEq + Eq + Hash`, identifiers must be *"unique among its siblings"*, and `TreeItem::new` *"errors when there are duplicate identifiers in the children."* Selection and open/closed state are stored as `Vec<Identifier>` paths, so the identifier must be stable across re-renders or the tree collapses/loses selection whenever data reloads. Use the folder's DB row id (or a full path segment guaranteed unique by a SQL constraint), not the display name.
Sources: <https://docs.rs/tui-tree-widget/latest/tui_tree_widget/struct.TreeItem.html>, <https://docs.rs/tui-tree-widget/latest/tui_tree_widget/struct.TreeState.html>

**3.11 Terminal restore is best-effort; do not make it a security control.**
The panic hook covers panics under both the unwinding and aborting runtimes, but nothing covers `SIGKILL`, `SIGSEGV`, or an OOM kill — those leave raw mode enabled and the alternate screen active. Corollary: a `Drop`-based "zero the key on exit" is not a guarantee either. This is consistent with the map's threat model (memory scraping is out of scope) but means the *interaction* design must not promise "the key is gone the moment you quit".
Sources: <https://doc.rust-lang.org/std/panic/fn.set_hook.html>, <https://docs.rs/ratatui/latest/ratatui/fn.restore.html>

**3.12 Nothing in this stack zeroizes.**
`rpassword::read_password() -> std::io::Result<String>`, dialoguer returns `String`, `Masked` wraps a `Cow<'a, str>`, and ratatui's `Buffer` holds the rendered cells. Every one of those is a plain heap allocation that will be freed without wiping. This is the map's already-deferred "memory hygiene policy" item — recording it here so the deferral is a decision and not an oversight. If `zeroize`/`secrecy` is later adopted, the seams are: the value returned from the password prompt, the `String` handed to `Masked`/`TextArea`, and the string handed to `Clipboard::set_text`.
Sources: <https://docs.rs/rpassword/latest/rpassword/>, <https://docs.rs/ratatui/latest/ratatui/text/struct.Masked.html>

**3.13 Pin the third-party widgets.**
`tui-tree-widget` and `tui-textarea` are single-maintainer crates outside the ratatui org (`ratatui-textarea` is the org's fork of the latter). ratatui 0.30 split into `ratatui-core` / `ratatui-widgets` / `ratatui-crossterm` explicitly to give third-party widget crates a more stable API surface, but a ratatui minor bump can still strand a widget crate. Pin exact versions and treat "the tree widget has not updated yet" as a real upgrade blocker.
Sources: <https://ratatui.rs/highlights/v030/>, <https://ratatui.rs/showcase/third-party-widgets/>, <https://github.com/ratatui/awesome-ratatui>

---

## 4. Recommended stack (summary)

| Need | Choice | Status |
| --- | --- | --- |
| TUI framework | `ratatui` 0.30 + `crossterm` backend | straightforward |
| Terminal lifecycle | `ratatui::run()` / `init()` + `restore()` | straightforward |
| Masked display | `ratatui::text::Masked` | native |
| Masked/text input | `tui-textarea` (`set_mask_char`) | third-party, solved |
| Folder tree | `tui-tree-widget` 0.24 | third-party, solved |
| Flat/filtered lists | `List` + `ListState` | native |
| Incremental search | SQL query over the plaintext name columns + custom selection re-mapping | **custom** |
| CLI password prompt | `rpassword` (`/dev/tty`, echo off) | straightforward |
| Suspend/resume | manual: restore → `signal_hook::low_level::raise(SIGTSTP)` → re-enter | **custom** |
| Idle auto-lock | `event::poll` timeout + wall-clock `Instant` | **custom** |
| Clipboard (local) | `arboard` 3.6 + `wayland-data-control` + `exclude_from_history()` + `wait_until()` | straightforward, with lifetime rules |
| Clipboard (SSH) | `crossterm::clipboard::CopyToClipboard` (OSC 52), with detection/fallback | **custom** |

Alternatives named for completeness: ratatui also supports `termion` and `termwiz` backends, but both require more work for panic restore than crossterm (ratatui's panic-hook recipe calls crossterm *"the simplest approach"* and leaves the termwiz variant as a TODO), and crossterm is the one carrying the OSC 52 clipboard command we need for SSH. No reason to deviate.
Source: <https://ratatui.rs/recipes/apps/panic-hooks/>
