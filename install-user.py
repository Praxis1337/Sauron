#!/usr/bin/env python3
"""Install the release build and start Sauron at each graphical login."""
import os
from pathlib import Path
import shutil
import tempfile


def atomic_install(destination, mode, write):
    destination.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.NamedTemporaryFile(dir=destination.parent, delete=False) as out:
        temporary = Path(out.name)
        try:
            write(out)
            out.flush()
            os.fchmod(out.fileno(), mode)
            os.fsync(out.fileno())
            out.close()
            temporary.replace(destination)
        finally:
            temporary.unlink(missing_ok=True)


def xdg_dir(name, fallback):
    value = Path(os.environ.get(name, ""))
    return value if value.is_absolute() else Path.home() / fallback


def exec_argument(path):
    text = str(path)
    if any(ord(c) < 32 for c in text):
        raise ValueError("The installation path contains a control character")
    # Desktop-entry string escaping is decoded before Exec argument quoting.
    quoted = "".join(("\\" + c) if c in '\\"$`' else c for c in text)
    return '"' + quoted.replace("\\", "\\\\").replace("%", "%%") + '"'


def remove_legacy_binary(path):
    if path.is_file() and not path.is_symlink():
        path.unlink()
        for folder in (path.parent, path.parent.parent):
            try:
                folder.rmdir()
            except OSError:
                break


def main():
    release = Path(__file__).resolve().parent / "target/release/sauron"
    data = xdg_dir("XDG_DATA_HOME", ".local/share")
    binary = data / "sauron-app/bin/sauron"
    legacy_beaucold = data / "beaucold-app/bin/beaucold"
    legacy_screenguard = data / "screenguard-app/bin/screenguard"
    autostart = xdg_dir("XDG_CONFIG_HOME", ".config") / "autostart"
    icon = data / "icons/hicolor/512x512/apps/sauron.png"
    launcher = data / "applications/sauron.desktop"
    entry = autostart / "sauron.desktop"
    common = ("[Desktop Entry]\nType=Application\nName=Sauron\n"
              "Icon=sauron\nStartupWMClass=sauron\nTerminal=false\n")
    desktop = common + f"Exec=/usr/bin/env SCREENGUARD_LOGIN=1 {exec_argument(binary)} --gui\n"
    menu = (common + "Comment=Remote-access alerts and encrypted folders\n"
            "Categories=Utility;Security;\n"
            f"Exec={exec_argument(binary)} --gui\n")
    with release.open("rb") as source:
        atomic_install(binary, 0o755, lambda out: shutil.copyfileobj(source, out))
    with (Path(__file__).resolve().parent / "assets/sauron.png").open("rb") as source:
        atomic_install(icon, 0o644, lambda out: shutil.copyfileobj(source, out))
    atomic_install(entry, 0o644, lambda out: out.write(desktop.encode()))
    atomic_install(launcher, 0o644, lambda out: out.write(menu.encode()))
    # Remove pre-rename entries and binaries so Sauron does not start twice.
    (autostart / "beaucold.desktop").unlink(missing_ok=True)
    (autostart / "screenguard-rust.desktop").unlink(missing_ok=True)
    (data / "applications/beaucold.desktop").unlink(missing_ok=True)
    remove_legacy_binary(legacy_beaucold)
    remove_legacy_binary(legacy_screenguard)
    print(f"Installed {binary}\nSign-in entry {entry}\nLauncher {launcher}\nIcon {icon}")


if __name__ == "__main__":
    main()
