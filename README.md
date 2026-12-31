<p align="center"><img src="assets/icon.png" width="128" alt="fm icon"></p>

<h1 align="center">fm</h1>

A keyboard-first GUI file manager written in Rust, with vim keys and a
[yazi](https://github.com/sxyazi/yazi)-style three-pane layout. It is a
regular desktop window (built with [egui](https://github.com/emilk/egui)),
not a terminal app. You never need the mouse, but it still works.

📖 **Documentation: [the wiki](https://github.com/AndriySuprunenko/fm/wiki)**

![fm: the Places sidebar, the current folder with Modified / Size / Kind columns, and a syntax-highlighted preview](docs/screenshots/main.png)

## Features

- **Vim navigation:** `hjkl`, counts (`5j`, `3gt`), multi-key sequences
  (`gg`, `gh`), visual mode, `/` search with `n` / `N`, a `:` command line,
  and a which-key popup that shows what can follow a prefix.
- **File operations:** yank / cut / paste (name clashes get `_1`), move to
  Trash, permanent delete with a confirmation, create, and rename. Copies and
  moves run in the background with a progress bar, speed and time left, and
  `Ctrl-c` cancels them without leaving half-copied files behind.
- **Undo and redo (`u` / `Ctrl-r`):** trash, move, rename, bulk rename, copy,
  create and extract can all be undone. Trashed files come back from the
  Trash; nothing is ever deleted permanently by undo. Only `D` (permanent
  delete) can't be undone.
- **Bulk rename:** mark several files and press `r` to edit all their names
  as text, either in the built-in editor or in your own editor
  (`general.editor` in the config).
- **Tabs:** each tab keeps its own folder, cursor and history.
- **Previews:** syntax-highlighted text, images, folder listings, a hex dump
  for binary files, and Quick Look thumbnails on macOS (PDF, Office, video…).
  Previews load in the background and are cached. A details card under
  the preview shows the type, size, pixel size or line count, date and
  permissions.
- **Themes:** 18 presets that color the whole app, folders, file icons and
  code previews to match: fm's own dark, light and classic, Tokyo Night,
  Catppuccin (Mocha, Macchiato, Latte), Kanagawa, Rosé Pine (and Dawn),
  Gruvbox (dark, light), Nord, Dracula, One Dark, Mono and Solarized (dark,
  light). Pick one in Settings (`⌘,`) or with `theme.mode` in the config. By
  default fm follows the system's light / dark mode, and you can pick a theme
  for each.

  ![All theme presets](docs/screenshots/themes.jpg)
- **Three views (`\`):** columns (parent / current / preview), where the
  current folder also shows Modified, Size (folders too: counted in the background, see
  `folder_sizes`) and
  Kind as the pane gets wider; a grid of icons with thumbnails for
  images, PDFs and videos; or a split view with two folders side by side.
  Switch with `\`, `:view`, or the buttons at the top right. In the grid,
  `h` `j` `k` `l` move between tiles.
- **Split view:** two folders side by side, each with its own history.
  `w` (or a click) moves to the other side, and `C` / `M` copy or move the
  marked files there. Yank and paste work across the sides too.
- **Big preview (`Space`):** the preview fills most of the window; `j` / `k`
  go through the files while it stays open.
- **Archives:** zip, tar (gz, bz2, xz, zst), 7z, rar and more show their
  contents as a tree in the preview; `E` extracts them next to the archive.
- **Fuzzy find (`z`):** fuzzy-search every file below the current folder,
  respecting `.gitignore`. Results appear while the search is still running.
- **Bookmarks:** `m a` remembers the folder and the hovered file under the
  letter `a`; `' a` takes you back. `''` returns to the previous folder.
  Bookmarks are kept between runs.
- **Jump (`Z`):** go back to frequent or recent folders, ranked the way
  zoxide ranks them.
- **Settings window (`⌘,` or the gear):** change the theme, opacity, blur,
  colors, pane widths, keys, shell commands and which app opens each file type.
  Changes apply as you make them and are saved to the config file, keeping
  your comments.
- **Right-click menu:** open, Quick Look, rename, copy / cut, copy the path,
  reveal in Finder, move to Trash, and set an image as the desktop picture.
- **Compress (`gz`):** zip a folder into `<folder>.zip` (several items:
  `Archive.zip`), from the keyboard or the right-click menu.
- **Office files** open in Word, Excel or PowerPoint when they're installed.
- **Config file:** set your own keymap, colors, syntax theme, pane ratios and
  zoom, a see-through blurred window, which app opens which file types, and
  bind shell commands to keys. Changes apply as soon as you save.
- **Stays running:** like other Mac apps, `q` (or the red button) only
  closes the window; copies keep going, and the Dock icon brings fm back
  where you left it. `Q` or `⌘Q` quits.
- **Places sidebar:** favorites, your bookmarks, and every disk that's
  plugged in with its free space and an eject button (`gp` from the
  keyboard). `left_pane = "parent"` brings back yazi's parent pane.
- **Drag and drop:** drag files onto a folder, the other side of the split
  view or a place. A drop moves (hold `⌥` to copy). Files dropped in from
  Finder are copied in, and files dragged out of fm go to any app (Finder,
  Mail, a browser…) as copies.
- **Always current:** folders refresh by themselves when other apps change
  their files.
- **Tiling-friendly:** hide the title bar (or all window decorations), and the
  panes keep their proportions when a tiling window manager resizes the window.

## Screenshots

| | |
|---|---|
| ![Grid view with thumbnails](docs/screenshots/grid.png) | ![Big preview](docs/screenshots/quicklook.png) |
| **Grid view (`\`):** tiles with image and Quick Look thumbnails | **Big preview (`Space`):** `j` / `k` go through the files |
| ![Fuzzy find](docs/screenshots/find.png) | ![Jump to a recent folder](docs/screenshots/jump.png) |
| **Fuzzy find (`z`):** matched letters are highlighted | **Jump (`Z`):** recent folders ranked by frecency |
| ![Bookmarks](docs/screenshots/marks.png) | ![Visual mode selection](docs/screenshots/select.png) |
| **Bookmarks (`'`):** folder plus the file under the cursor | **Visual mode (`v`):** select a range, then yank or cut |
| ![Type a path](docs/screenshots/goto.png) | ![Archive preview](docs/screenshots/archive.png) |
| **Type a path (`Ctrl-L`):** `Tab` completes folder names | **Archives:** the contents as a tree; `E` extracts |
| ![Split view](docs/screenshots/split.png) | ![Image preview](docs/screenshots/image.png) |
| **Split view:** `w` switches sides, `C` / `M` copy or move across | **Image preview** with size and pixel dimensions |

## Install

### Download the app (macOS 11+)

Download **fm-x.y.z.dmg** from [Releases](https://github.com/AndriySuprunenko/fm/releases),
open it, and drag **fm** onto **Applications**. It runs on Apple silicon and
Intel Macs.

Test builds aren't signed with an Apple Developer ID, so macOS blocks the
first launch: open fm once, then go to **System Settings → Privacy & Security**
and click **Open Anyway** (on macOS 14 and older: right-click fm → **Open**).

### Build from source

You need a recent stable Rust toolchain (edition 2024, Rust 1.85 or newer).

```sh
git clone https://github.com/AndriySuprunenko/fm
cd fm
cargo install --path .
```

Then run `fm` to open the current folder, or `fm <path>` to open another one.
After pulling new changes, run `cargo install --path .` again to update.

> **macOS:** macOS ships its own `/usr/bin/fm` (Apple's Foundation Models
> CLI), which comes before `~/.cargo/bin` in `PATH`, so a plain `fm` starts
> Apple's tool. Add an alias to your `~/.zshrc`:
>
> ```sh
> alias fm="$HOME/.cargo/bin/fm"
> ```

fm is developed on macOS. Trash, Quick Look previews and `open` for files
are macOS-specific today; Linux and Windows may build but are untested.

## Keys

Press `?` inside fm to see the full list, including your own changes.

| Keys | Action |
|---|---|
| `j` `k` / `↓` `↑` | move down / up |
| `h` / `l` / `Enter` | parent folder / open folder or file |
| `gg` `G` | first / last entry (`N gg`: line N) |
| `Ctrl-d` `Ctrl-u` / `Ctrl-f` `Ctrl-b` | half page / page down, up |
| `H` `L` | back / forward in history |
| `gh` `gd` `gD` `g/` | go to Home, Downloads, Desktop, `/` |
| `gp` | Places sidebar: `j` `k`, `Enter` go, `e` eject |
| `Space` | big preview over the window (`j` `k` next file, `Space` / `Esc` close) |
| `Tab` / `v` / `Ctrl-a` | mark / visual mode / mark all |
| `y` `x` `p` `P` | yank, cut, paste, paste and overwrite |
| `Y` / `X` | cancel yank / cut |
| `d` / `D` | move to Trash / delete permanently |
| `a` | create (end the name with `/` for a folder) |
| `r` | rename (with marked files: bulk rename) |
| `u` / `Ctrl-r` | undo / redo trash, move, rename, copy, create, extract |
| `E` | extract the archive(s) here |
| `J` `K` | scroll the preview |
| `t` `gt` `gT` `]` `[` `Ctrl-w` | new, next, previous, close tab |
| `/` `n` `N` | search in folder, next / previous match |
| `z` / `Z` | fuzzy find files / jump to a folder |
| `m` + letter / `'` + letter | set bookmark / go to bookmark |
| `''` | back to the previous folder |
| `Ctrl-c` | cancel running copies / moves |
| `.` | show / hide hidden files |
| `Ctrl-s` | show / hide the sidebar |
| `\` | switch view: columns, grid or split |
| `w` / `C` / `M` | split view: other side / copy there / move there |
| `on` `om` `os` `ok` | sort by name, date, size, kind (again: reverse); `or` reverses; remembered per folder |
| `R` | reload |
| `:` | command line |
| `Ctrl-L` / `⌘L` | type a path in the path bar (`Tab` completes) |
| `?` | help |
| `q` / `Q` | close the window (fm keeps running; click the Dock icon to bring it back) / quit |

Commands: `:cd <path>` (a file: its folder, with the file selected), `:e <file>` (open it, like Enter), `:tabnew [path]`, `:tabclose`, `:hidden`, `:marks`,
`:delmarks a b` (or `:delmarks!`), `:undo`, `:redo`, `:undolist`, `:extract`,
`:view [columns|grid|split]`, `:sort name|modified|size|kind|reverse|default`,
`:settings` (the Settings window, also `⌘,`), `:wallpaper` (set the image as desktop picture), `:zip` (compress), `:config` (opens the config file),
`:source` (reloads it), `:help`, `:q`, and `:N` to go to line N.

The `:` line suggests commands as you type: `Tab` / `Shift-Tab` pick one, and
file and folder names, sort orders and views complete too (`:e src/ma` + `Tab`). `↑` / `↓`
(or `Ctrl-p` / `Ctrl-n`) recall earlier commands that start with what you typed,
like vim; `/` searches have their own history. Both are kept across restarts.

The mouse works too: click to select, double-click to open, use the
sidebar / back / forward / up buttons left of the path bar, the gear for
Settings, click a path
segment, a place or the parent pane to go there, click the empty part of
the path bar to type a path, drag files onto folders (⌥ copies) or out to other apps, and drag
the pane borders.

## Config

The config file is `~/.config/fm/config.toml` (or `$XDG_CONFIG_HOME/fm/`, or
the path in `$FM_CONFIG`). Run `:config` to create it from a fully commented
template that lists every option and default key, or change most options in
the Settings window (`⌘,`). Example:

```toml
[general]
show_hidden = true
folder_sizes = true     # add up folder sizes in the background; false: item counts
editor = "kitty nvim"   # bulk rename and :config; $FM_EDITOR takes priority
ratios = [1, 4, 3]      # parent : current : preview
zoom = 1.1
hide_window_decorations = "titlebar-only"   # or "yes"; applies at startup
view = "split"          # or "grid"; first-run view, then fm remembers yours
left_pane = "parent"    # parent folder instead of the Places sidebar

[theme]
mode = "tokyo-night"    # a preset: dark, light, catppuccin-mocha, kanagawa, rose-pine …
# mode = "system"       # the default: follow the system's light / dark mode, with:
# light = "catppuccin-latte"
# dark = "nord"
syntax = "base16-ocean.dark"
dir = "#9fb4ff"
opacity = 0.85          # see-through window…
blur = 30               # …with the desktop blurred behind it (macOS)

[theme.icons]
code = "#f0a35e"        # also: folder, text, image, video, audio, archive, data, other

[open]                  # which program opens which files
md = "Typora"           # an app…
"jpg,png" = "Pixelmator Pro"
code = "kitty nvim"     # …or a command; also kinds: image, video, text…

[keymap]
down = ["j", "<C-n>"]
find = "<C-p>"

[[run]]
keys = "<C-o>"
cmd  = 'code "$@"'     # marked (or hovered) files are "$@"
desc = "open in VS Code"
```

The folders that `Z` remembers and your bookmarks are stored in
`~/.local/share/fm/` (or in `$XDG_DATA_HOME/fm/`).

See [Configuration](https://github.com/AndriySuprunenko/fm/wiki/Configuration)
in the wiki for every option.

### Build the app and DMG yourself

```sh
scripts/make-dmg.sh             # dist/fm.app and dist/fm-<version>.dmg (universal)
scripts/make-dmg.sh --install   # …and copy fm.app to /Applications
scripts/make-dmg.sh --publish   # …and upload the DMG to a GitHub pre-release
```

A universal build needs both Rust targets
(`rustup target add aarch64-apple-darwin x86_64-apple-darwin`); use `--native`
to build for your Mac only. See `scripts/make-dmg.sh --help` for signing with
a Developer ID.

## Development

```sh
cargo run -- <path>          # run a debug build
cargo test                   # unit tests
FM_KEYS="zmain" cargo run    # debug builds: type keys at startup (for scripted checks)
```

The code is laid out by job: `app.rs` holds the state, `gui.rs` draws the
window, `keymap.rs` handles keys, `config.rs` reads the config, `ops.rs` does
file operations, `preview.rs` builds previews, `finder.rs` / `jump.rs` power
`z` / `Z`, and `bookmarks.rs` keeps the `m` / `'` bookmarks.

## License

[MIT](LICENSE)
