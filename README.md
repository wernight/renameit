Rename-It!
==========

Rename-It! is a software (Windows and Linux) to safely rename of thousands of files and folders at once via RegEx and all kind of other renaming filters. See the [wiki](/wiki) section for more details.

Download latest version from http://download.beroux.com/renameit-4-dev-setup.exe

Thanks to *Giuseppe Pischedda* there is now a 64-bit working shell extension, you can see his website at http://www.software-on-demand-ita.com/Downloads/RenameIt

Rust version
------------

Rename-It! has been rewritten in Rust (`src/`). The original C++/MFC code is
kept in `apps/` for reference.

Download `RenameIt.exe` (Windows) or `RenameIt` (Linux) from the
[Actions](../../actions) artifacts, or from the Releases for tagged versions
(`v*` tags are built and attached automatically).

Build it yourself with [Rust](https://rustup.rs):

    cargo build --release      # target/release/RenameIt(.exe)
    cargo test                 # unit tests + the legacy system tests of test/

Usage:

    RenameIt [/X] [/F filter.rit] [/LOG log.txt] [/W] path [/R] [/A] [path [/R] [/A] ...]

Without `/X` the window opens with the files and filters loaded; with `/X`
the files are renamed from the command-line (exit code 0 on success).
Filter files (`.rit`) are compatible with the original version; examples are
in `setup/Filters/`.

Features: search and replace with plain text, wildcards or regular
expressions, macros (`$(FileName)`, `$(FileExt)`, ID3 tags...), number
series, case changes, renaming of any part of the path (moving files between
folders, renaming folder trees), detection of conflicts and invalid names
before renaming, cycles (`A->B, B->A`), and roll back if a renaming fails.

License
-------

Apache License 2.0, see [LICENSE](LICENSE) and [NOTICE](NOTICE). The Rust
version is a port of the original code by Werner Beroux and Markus Eriksson.
The licenses of the Rust libraries used are generated with
[cargo-about](https://github.com/EmbarkStudios/cargo-about)
(`cargo about generate about.hbs -o THIRD-PARTY-LICENSES.html`) and shipped
with the binaries.

Development (original C++ version)
----------------------------------

The project's directory stucture follows the Java BluePrints project conventions
(http://java.sun.com/blueprints/code/projectconventions.html).

Each folder should contain a README.txt explaining what should be in that folder.
Most names are self-explanatory.
