Rename-It!
==========

Rename-It! is a software (Windows and Linux) to safely rename of thousands of files and folders at once via RegEx and all kind of other renaming filters. See the [wiki](/wiki) section for more details.

Rename-It! has been rewritten in Rust. The original C++/MFC version (with its
Explorer shell extension) is in the history of this repository and at
https://github.com/wernight/renameit.

Download
--------

Download from the Releases (or the [Actions](../../actions) artifacts):

- `RenameIt-windows-x64-setup.exe`: installer for Windows (Start menu, optional
  desktop icon and "Rename with Rename-It!" in the Explorer context menu; no
  admin rights needed).
- `RenameIt-windows-x64.zip`: portable Windows version (`RenameIt.exe`).
- `RenameIt-linux-x64.tar.gz`: Linux version.

A merge into `master` with a new version in `Cargo.toml` publishes the
release `v<version>` automatically (`v*` tags pushed by hand are built and
attached to their release too). The Windows
binaries aren't signed yet: SmartScreen may ask to confirm ("More info", then
"Run anyway").

Build it yourself with [Rust](https://rustup.rs):

    cargo build --release      # target/release/RenameIt(.exe)
    cargo test                 # unit tests + the original system tests (tests/legacy/)

Usage:

    RenameIt [/X] [/F filter.rit] [/LOG log.txt] [/W] path [/R] [/A] [path [/R] [/A] ...]

Without `/X` the window opens with the files and filters loaded; with `/X`
the files are renamed from the command-line (exit code 0 on success).
Filter files (`.rit`) are compatible with the original version; examples are
in `filters/`.

Features: search and replace with plain text, wildcards or regular
expressions, macros (`$(FileName)`, `$(FileExt)`, `$(ModDate)`, `$(ModTime)`,
ID3 tags...), an editor for the tags of MP3 files (all the checked files at
once or one by one, track numbering), number series, case changes, automatic numbering of duplicate
names (`name (2)`, `name (3)`...), renaming of any part of the path (moving files between
folders, renaming folder trees), the last used filters restored at start,
detection of conflicts and invalid names
before renaming, cycles (`A->B, B->A`), and roll back if a renaming fails.

License
-------

Apache License 2.0, see [LICENSE](LICENSE) and [NOTICE](NOTICE). The Rust
version is a port of the original code by Werner Beroux and Markus Eriksson.
The licenses of the Rust libraries used are generated with
[cargo-about](https://github.com/EmbarkStudios/cargo-about)
(`cargo about generate about.hbs -o THIRD-PARTY-LICENSES.html`) and shipped
with the binaries.
