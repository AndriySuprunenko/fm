# Changelog

## Unreleased

- Fixed: shortcuts only worked with an English keyboard. They now go by the key you press when the keyboard is set to Ukrainian, Japanese or another non-Latin layout. Searches, names and the `:` line still get the letters you type.

## 0.4.8

- **Mono theme:** charcoal background, white text and soft muted colors, with a matching code theme. Set `mode = "mono"` (or `dark = "mono"`) under `[theme]`, or pick it in Settings.
- **Faster with big folders:** only the rows on screen are drawn, so scrolling a folder with thousands of files stays smooth; folders open about twice as fast. In the grid view, jumping with `G` now always scrolls to the cursor.
- Release builds are smaller and faster (link-time optimisation).

## 0.4.7

- **fm follows the system's light / dark mode by default:** if you never picked a theme, fm now uses its light theme while macOS is in light mode, instead of always the dark one. A theme you picked stays. To keep fm dark, choose fm Dark in Settings → Appearance → Theme, or set `mode = "dark"` under `[theme]`.

## 0.4.6

- **The theme can follow the system's light / dark mode:** pick "Same as system" in Settings → Appearance → Theme, or set `mode = "system"` under `[theme]`. fm then switches when macOS does, including the automatic switch between day and night. Choose any preset for each: `light = "catppuccin-latte"`, `dark = "nord"` (by default fm's own light and dark).

## 0.4.5

- Fixed: commands from the config (`[[run]]`, `[open]`, the editor) sometimes failed with "kitty: command not found" when fm was opened from the Dock or Finder. fm asks your shell for its PATH, but gave up after 3 seconds and blocked startup meanwhile; a slow shell config (oh-my-zsh, nvm, an update check) made it miss. Now it asks in the background with up to 20 seconds, and commands always get Homebrew's folders (`/opt/homebrew/bin`, `/usr/local/bin`), `~/.local/bin` and `~/.cargo/bin` too.

## 0.4.4

- **Sorting by size (`os`) uses folder sizes:** folders are ordered by the size of everything inside them (still before the files), and move into place as their sizes are counted. The cursor stays on the same item.

## 0.4.3

- **Folder sizes:** folders show the size of everything inside them, in the Size column and the Details card, like `du`. fm counts them in the background, the hovered folder first; a big folder shows its running total (`3.1G…`) until it is done. Sizes are remembered for 5 minutes, and `R` counts again. Links aren't followed and other disks aren't entered. To turn it off (for slow network drives), untick Settings → General → Folder sizes or set `folder_sizes = false`; folders then show their item count as before.
- **Big preview (`Space`) fits its content:** the window is as large as what it shows (a picture at its own size, a short file, a few folders) instead of always filling fm, and it keeps its size while the next item loads.
- The big preview of a **folder is a grid** of large icons with thumbnails for pictures and the size under each name (folders' sizes are counted too).
- The grid view also shows each item's size under its name.

## 0.4.2

- `Tab` on the `:` line completes **file names** too, not only folders (folders are listed first). `:cd` to a file opens its folder with the file selected.
- **`:e <file>`** (also `:open`, `:edit`) opens a file the way `Enter` does: its `[open]` app, unpacking an archive, or the default app. A folder is opened in fm.
- `Tab` in the path bar (`Ctrl-L`) completes file names too.

## 0.4.1

- **Command line completion and history:** `:` suggests commands as you type, with a short description of each; `Tab` / `Shift-Tab` pick one. Arguments complete too: folders for `:cd` and `:tabnew`, the orders for `:sort`, the views for `:view`. `↑` / `↓` (or `Ctrl-p` / `Ctrl-n`) recall earlier commands starting with what you typed, like vim, and `/` searches get the same. Both histories are saved in `~/.local/share/fm/`.

## 0.4.0

- **Theme presets:** Tokyo Night, Catppuccin Mocha / Macchiato / Latte, Kanagawa, Rosé Pine / Rosé Pine Dawn, Gruvbox dark / light, Nord, Dracula, One Dark and Solarized dark / light, next to fm's own dark, light and classic. A preset colors the window, folders, links, marks, file icons and code previews; set `theme.mode` or pick one in Settings, which shows a swatch of each. Code previews also gain bat's themes (Catppuccin, Dracula, Nord, Gruvbox, One Half, Monokai …), and Tokyo Night, Kanagawa and Rosé Pine get matching code themes made from their own colors.
- **Settings window** (`⌘,`, `:settings` or the gear at the right of the path bar): General, Appearance, Open with, Commands and Keys tabs. Changes apply right away and are written to `config.toml` in place, keeping your comments and the commented-out template lines.
- **Right-click menu** on files and folders: Open, Quick Look, Rename, Copy, Cut, Copy Path, Reveal in Finder, Move to Trash, and for images **Set as Desktop Picture** (also `:wallpaper`, or bind `set_wallpaper` to a key).
- **Compress (`gz`, `:zip` or the right-click menu):** zips the marked or hovered items next to them. One item is named after itself (`photos` → `photos.zip`), several become `Archive.zip`, and a taken name gets `_1`. Undo (`u`) removes the zip.
- Opening an archive (Enter or double-click on a zip, tar.gz, 7z, rar …) unpacks it right there in fm, like `E`, instead of Archive Utility unpacking it and jumping to Finder. Installers (.pkg), disk images (.iso), .jar files and comic books (.cbz) still open in their own apps, and an `[open]` entry (say `zip = "The Unarchiver"`) still wins.
- Word, Excel and PowerPoint files open in **Microsoft Office** when it's installed, instead of whatever macOS picks (often Pages or TextEdit). An `[open]` entry for the extension still wins.
- The help (`?`) and Settings windows scroll with `j` / `k`, `Ctrl-d` / `Ctrl-u`, `Ctrl-f` / `Ctrl-b`, `gg` / `G` (and the arrow, Page and Home / End keys).
- `fm path/to/file` opens the file's folder with the file selected (it used to fail with "Not a directory").

## 0.3.3

- A `[[run]]` command that starts an app which keeps running (such as `kitty -1 nvim`) no longer stays in the status bar until that app quits. After a moment it counts as launched and only reports back if it fails.

## 0.3.2

- **Drag files out** to other apps (macOS): drag files out of fm's window and drop them on Finder, the Desktop, Mail, a browser's upload box or an editor. The other app gets copies.

## 0.3.1

- Syntax highlighting for many more file types: TOML, INI, `.conf`, `.env`, plists, lock files, dotfiles such as `.zshrc`, nginx, Terraform, GraphQL, Svelte, Vue, Zig, Nix and more (bat's syntax collection).
- The preview pane no longer shrinks to a sliver in an empty folder.
- Long place names in the sidebar end in "…" instead of running into the free space.

## 0.3.0

- **Split view**: two folders side by side, a third choice in the view switcher (`\`, `:view split`). `w` or a click moves to the other side; `C` / `M` copy or move the marked (or hovered) files there, with progress and undo.
- **Places sidebar**: favorites, your `m` bookmarks and every disk that is plugged in, with free space and an eject button. `gp` moves through it from the keyboard (`e` ejects). Set `left_pane = "parent"` for the old parent-folder pane.
- **Drag and drop**: drag files onto a folder row, the other side of the split view, the parent pane or a place. A drop moves (hold `⌥` to copy); files dropped from Finder are copied in. Undo works.
- **Auto-refresh**: the folders on screen update by themselves when other apps change them.
- **Toolbar**: sidebar, back, forward and up buttons left of the path bar. `Ctrl-s` shows or hides the sidebar, and fm remembers it.
- **Sort order per folder**: sorting a folder changes only that folder, and fm remembers it. `:sort default` makes the current order the default for folders you haven't sorted.
- **See-through window**: `theme.opacity` (0.2 – 1.0) and `theme.blur` (0 – 64) for a translucent, blurred background.
- **Open with**: `[open]` in the config picks the app or command that opens files, by extension (`md = "Typora"`) or kind (`video = "IINA"`, `code = "kitty nvim"`).
- Hidden files are now hidden the way Finder hides them: besides dot files, files with the hidden flag and Windows system files on USB drives (`$RECYCLE.BIN`, `desktop.ini`, `System Volume Information`, `Thumbs.db`). `.` still shows them.

## 0.2.2

- `q` now closes just the window instead of hiding the app, so AeroSpace (and other tiling managers) no longer jump to another workspace, and fm's window doesn't come back by itself when you switch workspaces. The Dock icon, Spotlight or `open -a fm` bring it back.

## 0.2.1

- `q` and the red close button now only close the window: fm keeps running, and clicking its Dock icon brings it back as it was. `Q`, `:q` and `⌘Q` quit.
- fm keeps its own Dock icon after launch instead of switching to the egui logo.

## 0.2.0

### New

- **Undo and redo** (`u` / `Ctrl-r`) for trash, move, rename, bulk rename, copy, create and extract. Trashed files come back from the Trash.
- **Big preview** (`Space`): the preview fills the window, with sharp images, a details card and `j` / `k` to go through files.
- **Archives**: zip, tar (gz, bz2, xz, zst), 7z, rar and more show their contents as a tree in the preview; `E` extracts them.
- **Grid view** (`\`): tiles with thumbnails for images, PDFs and videos. `h` `j` `k` `l` move between tiles.
- **Folder details**: the current folder shows Modified, Size and Kind columns, with item counts for folders.
- **Sorting** by name, date, size or kind (`on` `om` `os` `ok`, `or` reverses, or click a column title). fm remembers the order and the view.
- **Type a path**: click the path bar or press `Ctrl-L` / `⌘L`; `Tab` completes folder names.
- **New look**: an ink-blue dark theme (plus light and classic), rounded rows, colored file-type icons, a details card under the preview, and free disk space in the status bar.
- The macOS title bar now takes the theme's color, like Ghostty.

### Fixed

- Moving files to the Trash failed with a permission error for some folders (for example a Desktop synced with iCloud Drive).

## 0.1.0

First test build: three panes with vim keys, fuzzy find (`z`), frecency jump (`Z`), bookmarks, tabs, visual mode, yank / cut / paste with progress, bulk rename, previews and a TOML config.
