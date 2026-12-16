# Contact Hub AppImage for Linux x86-64

After downloading `ContactHub-x86_64.AppImage`, verify its SHA-256 against the
build's checksum file. Mark the image executable and start it from the file
manager or a terminal.

```bash
sha256sum --check ContactHub-x86_64.AppImage.sha256
chmod +x ContactHub-x86_64.AppImage
./ContactHub-x86_64.AppImage
```

The image includes Python and both locked plugin environments. The verified
desktop binaries use the same system libraries as the Ubuntu 24.04 tarball,
including GTK 3, WebKitGTK 4.1 and a working Secret Service keyring. Tray mode
uses the system AppIndicator library and a compatible desktop panel. For a
machine without FUSE support, run `./ContactHub-x86_64.AppImage --appimage-extract-and-run`.

Contact Hub uses its regular `contact-hub-ng` data directory and desktop
keyring. An absolute `CH_DATA_DIR` can select an existing rebuild profile or
a fresh directory outside the image. Settings, caches and sessions live in
the user's writable data directories. Legacy import remains an explicit
operation in the separate command-line utility, which is included as `bin/ch`
in the image's extracted contents.

## Cloud build

Dispatch **Linux AppImage** on the exact commit of a successful **Verify** run
and enter that run's ID. This workflow checks the passing report and the
original Rust artifact ZIP, then packages those exact desktop and CLI
binaries with the commit's plugin sources, dependency locks and SDK. It uses
versioned and SHA-256-pinned upstream releases of CPython, uv, appimagetool and
the embedded AppImage runtime. Dependency downloads and the locked `pyaes`
source build take place in the packaging job.

The workflow starts the AppImage in extraction mode, checks both native binaries
against the Verify archive and starts each plugin through its actual manifest
entry from the read-only AppDir. The native desktop opens on Xvfb with a fresh
data directory and an isolated keyring. The smoke runs in a network namespace
without Internet access. The workflow retains the image and checksum for seven
days after it passes. `BUILD.json` in the image records the Verify commit and
run, the original ZIP digest and hashes for the preserved bundle files.
