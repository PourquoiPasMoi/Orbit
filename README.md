<img src="brand/Orbit/Orbit.png" width="80" alt="Orbit">

# Orbit

A Windows file manager built with Rust, Tauri 2 and TypeScript. Search an indexed drive, preview files with Space and explore disk usage in an interactive treemap.

[Download for Windows x64](https://github.com/PourquoiPasMoi/Orbit/releases/latest) · [Release history](https://github.com/PourquoiPasMoi/Orbit/releases)

## Install

Run the x64 setup program from the latest release. It installs for the current Windows account. Windows may show an unknown publisher warning because the installer has no Authenticode certificate. The release includes a SHA-256 checksum and a separate signature for the in-app updater.

To have folders, drives and **Win+E** open in Orbit, enable **Settings → Make Orbit my default file manager**. Turn it off there to restore the previous settings. Windows still handles the desktop, taskbar, special shell locations, file dialogs and apps that call Explorer directly. Disable integration before moving the executable. If needed, run `orbit.exe --restore-integration` from the installed directory.

The installed app checks GitHub 20 seconds after startup and hourly while running. **Settings → Check for updates** checks immediately. Orbit downloads newer stable releases, verifies their signature and waits for file operations and dialogs to finish before starting the Windows installer. The app closes during installation.

## Getting around

- **Home** shows favorite folders, drive capacity, and the 100 most recently modified files directly in Desktop, Documents, Downloads and Pictures. The ring center reports drive usage. The legend shows shares of indexed logical file sizes.
- **Ctrl+K** focuses search. **Ctrl+L** opens a path. **Alt+Left**, **Alt+Right**, and **Alt+Up** navigate. Double-click or press Enter to open. Right-click for file actions, including Open location. Starred paths and preferences stay in the local WebView profile.
- **Ctrl+Shift+N** makes a folder. **F2** renames. **Ctrl+C**, **Ctrl+X**, and **Ctrl+V** operate inside Orbit. Delete asks for confirmation before using the Recycle Bin. For cross-drive folders, copy and verify first. The app refuses name collisions. An interrupted batch can leave partial copies or earlier moves in place.
- **Storage** shows the largest 32 direct children in a treemap, the largest 500 in the item list and up to 50 largest files in a subtree. Select a folder to drill down. Select a file to show its location. Disk usage can differ from summed logical lengths because of hard links, sparse files, compression and permissions.
- **F5** refreshes the listing. In Search and Storage it also requests a scan. Use **Scan drive** to refresh on demand or choose another location with the adjacent arrow. The first scan defaults to C. A new completed scan replaces the previous index. Enable rescanning on launch in Settings to refresh on startup.


## Preview and organize

- Select an item and press **Space**. Use the arrow keys to browse previews and **Space** or **Esc** to close.
- Supported previews include common images, UTF-8 text, PDF pages, Word documents (`.doc`, `.docx`), spreadsheets (`.xls`, `.xlsx`, `.csv`), folder contents and audio or video supported by WebView2. Other items show file information. Images are limited to 16 MiB and 16 megapixels, PDFs to 64 MiB, text to 64 KiB, Office documents and CSVs to 16 MiB (200,000 characters for Word, 500 rows × 50 columns per sheet) and folder listings to 128 entries.
- Drag files onto folders or into the current directory and choose **Copy** or **Move**. Dragging to another program offers a copy.
- Right-click a folder to pick a color, label and tags. Files can also have labels and tags. These are local to Orbit and associated with paths.

## Offline conversion and compression

Right-click a file and choose **Convert to**. Output is saved alongside the original with a unique name. Orbit performs the conversion locally.

| Input | Output |
| --- | --- |
| PNG, JPG/JPEG, WebP, BMP, GIF, ICO | Another listed image format or PDF |
| XLSX, XLS, CSV | All visible worksheets to PDF or a selected sheet to PDF, PNG, JPG or CSV |
| DOC, DOCX | Text-only PDF or plain text |
| Files and folders | ZIP archive |

**Compress image** offers quality and longest-edge controls. Only the first frame is converted. JPEG and PDF flatten transparent pixels onto white. PNG compression can reduce the palette to 256 or 64 colors. A compressed copy is saved only when smaller. Images are limited to 64 MiB and 100 megapixels. ZIP archives accept up to 256 MiB of input and are unencrypted.

Document conversion accepts up to 16 MiB. Spreadsheet export uses formatted values including hidden rows and columns on visible sheets. It omits charts and custom styling. PDF pages are rasterized. Limits include 10,000 rows, 100 columns, 200,000 cells, 200 PDF pages and 64 MiB of output. Word conversion reads up to 200,000 characters. Oversized exports fail instead of using the cropped preview.

Pin folders by dragging them onto Favorites or using the context menu. Use **+** beside Drives to map a network drive. Sorting by Type groups items under category headings. The update dialog shows the current phase and download progress and can run in the background.

## Search

Words match filenames in any order, case-insensitively. Exact and prefix matches score higher. If there are no hits, a short query gets a spelling-tolerant second pass. The best 300 results are shown, with the total in the footer. Filters can be combined.

| Example | What it finds |
| --- | --- |
| `annual report ext:pdf,docx` | Both words in PDF or Word filenames |
| `in:downloads newer:7d` | Items modified in the last seven days under a folder containing “downloads” |
| `type:video size:>1gb` | Videos over 1 GiB |
| `type:folder photos` | Folders matching photos |
| `size:10mb..100mb` | Files inside an inclusive size range |

## Scope and privacy

The index holds names, hierarchy, modification dates and logical sizes, without reading file contents. It skips reparse points and unreadable entries. Browsing is live when a folder opens. Search and storage use a snapshot. A rescan updates external changes. Orbit requests a background refresh for its own successful mutations within the indexed location. Search can use the previous snapshot while scanning.

The unencrypted metadata cache lives at `%LOCALAPPDATA%\Orbit\index-v1.bin`. Close Orbit and remove this cache to rebuild on next launch. The cache can include private names and paths. No analytics or remote search service is used. Mapped drives are queried for capacity. Deep scans of mapped or cloud drives require choosing them.


## Encrypted folders

**Back up first. There is no passcode recovery.** This experimental vault format has not had an independent security audit. Test with copies before using important data.

Right-click an ordinary local folder and choose **Lock folder**. Use a long, unique passphrase of at least 12 characters. Orbit writes a sibling `.orbitvault` file with Argon2id and XChaCha20-Poly1305, reads it back and compares it with the source before removing the originals. Double-click to browse the encrypted archive in a read-only viewer. Back from the root, Escape, Lock now or the idle timer closes it. Images, UTF-8 text, Word documents (`.doc`, `.docx`), and spreadsheets (`.xls`, `.xlsx`, `.csv`) up to 16 MiB can be previewed, with plain text limited to 65,536 characters, Word text to 200,000 characters, and spreadsheets to 500 rows × 50 columns per sheet. To edit files, choose **Restore permanently**. This authenticates the archive and verifies the restored folder before removing the vault.

Under **Settings → Passcodes & encryption**, set an idle timeout (1–1440 minutes, default 5) and optionally configure a shared master passcode. Orbit stores a salted Argon2id verifier locally. Type the master passcode when locking or choose a separate password. Changing the master passcode affects future locks only. Older vaults still need their original passcodes. The master passcode cannot recover separate passwords.

Make sure there is enough free space for both copies. Keep a separate backup and avoid editing or syncing the folder during conversion.

The outer name and size remain visible. Local history, previous indexes, backups, synced copies and deleted data can retain information. Removal is ordinary filesystem deletion. An interruption may leave a partial folder or plaintext behind. Check both locations after an error. Links, alternate streams, system locations and some file attributes are unsupported. Restoring permissions can require the original Windows account.

## Development

Use Windows x64, Node.js 22.12 or newer, Rust with the MSVC toolchain, Windows C++ Build Tools and WebView2.

```powershell
npm.cmd ci
npm.cmd run desktop
npm.cmd run build
cargo test --locked --release --manifest-path src-tauri/Cargo.toml
cargo clippy --locked --release --manifest-path src-tauri/Cargo.toml --tests -- -D warnings
```

### Publishing a release

The maintainer updates the version in the npm, Cargo and Tauri manifests and lockfiles, commits it and pushes to main. From a clean checkout with PowerShell 7.4+, GitHub CLI and the original private signing key, run the following with a local release notes file.

```powershell
./scripts/release.ps1 -Notes ../release-notes.md -Publish
```

Omit `-Publish` for a local build. The script reads the Tauri signing environment variables or a Windows user-protected local key configuration. Keep the key and password backed up privately. The script builds and checks the installer, then publishes the setup file, signature, checksum and `latest.json` together. A tag alone does not deliver an update. Existing installations require signatures matching their embedded public key.

## Local performance observations

On the development PC, about 2.70 million entries took 45.07 s on the initial system drive traversal and 6.47–6.69 s on repeat scans. An existing snapshot loaded in 145 ms with a warm filesystem cache. Sample indexed queries ran in 2–8 ms and a typo fallback in 32–34 ms. Those times measure Rust work only. The frontend waits 24 ms after input and renders visible rows. The compact index had about 178 MiB of allocated table and name capacity. WebView, process overhead, working buffers and simultaneous old and new snapshots add memory.

To reproduce the optional read-only benchmarks, run `cargo test --manifest-path src-tauri/Cargo.toml --release benchmark_drive -- --ignored --nocapture` and, with a saved index, substitute `benchmark_cache`. Timings depend on drive state, computer and permissions.
