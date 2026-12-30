# How Sauron Works

> Back to [Documentation Index](README.md)

Three maps of what happens inside Sauron, then the problems that were hardest to solve. Each part has a guide of its own with the details: [Architecture](architecture.md), [Browser encryption](browser-encryption.md), [Share](share.md), and the others in the [index](README.md).

---

## 1. One program, several jobs

There is a single `sauron` file. The main app starts more copies of it for the windows that must appear above everything else, so an alert still reaches you when Sauron's own window is closed. The watchers, the island and the dimming each run on threads of their own:

```mermaid
flowchart LR
    subgraph Post["Your post"]
        NET["Network connections"]
        SES["Sessions and logins"]
        CAP["Screen captures"]
        DEV["Camera and microphone"]
    end

    subgraph Main["sauron --gui"]
        WATCH["Watchers"]
        CORE["App state"]
        PAGES["Window"]
        ISLAND["The island"]
        COAT["Screen dimming"]
    end

    subgraph Cards["Copies of sauron, one per window"]
        ALERT["Alert"]
        BREAK["Eye break"]
        UPD["Update card"]
    end

    NET --> WATCH
    SES --> WATCH
    CAP --> WATCH
    DEV --> WATCH
    WATCH --> CORE
    CORE --> PAGES
    CORE --> ISLAND
    CORE --> COAT
    PAGES ~~~ ALERT
    ISLAND ~~~ BREAK
    COAT ~~~ UPD
    CORE ==> Cards
```

---

## 2. Opening a protected browser

```mermaid
sequenceDiagram
    participant You
    participant Menu as App menu
    participant Sauron
    participant Vault as gocryptfs

    You->>Menu: Click Firefox
    Menu->>Sauron: sauron --browser firefox
    alt Already open
        Sauron->>You: Starts Firefox at once
    else Locked
        Sauron->>You: Asks to unlock Firefox only
        You->>Sauron: Password, phone or face
        Sauron->>Vault: Opens that profile, at its usual path
        Sauron->>You: Starts Firefox
    end
    You->>Sauron: Closes Firefox
    Sauron->>Vault: Clears its caches and locks the profile
```

---

## 3. Sending a file to another post

The code is never sent, and a wrong one reveals nothing, not even the file's name:

```mermaid
sequenceDiagram
    participant A as Your post
    participant B as Their post

    B->>B: Receive is on, with a 6-digit code
    Note over A,B: They tell you the code
    A->>B: Key exchange from the code (SPAKE2)
    B->>A: Proves it knows the code
    A->>B: Proves it too, then offers the file (encrypted)
    B->>B: Accept or Decline
    B->>A: Accepted, with what it already has
    loop Up to 256 KiB at a time
        A->>B: Encrypted piece (AES-256-GCM)
    end
    B->>B: Moves the finished file into place, never over another
```

---

## 4. The hard parts

A few of the problems underneath, and how Sauron handles them:

1. **A top-bar island without a GNOME extension.** Extensions are locked, so the island is an ordinary X11 window placed exactly over GNOME's clock. Its glass is real: it reads what's behind it, blurs it and draws on top. Notifications and music arrive over D-Bus.
2. **Dimming that can't lock you out.** The screen is dimmed through its own colour tables, so GNOME's menus and overview are dimmed too and nothing sits over what you click. Those tables outlive a program that crashes, so what to put back is written down before they change, and a small helper puts it back if Sauron goes away.
3. **Encrypting a folder in place, safely.** Files are copied into a private `gocryptfs` mount, checked, and only then swapped with the original in a single atomic step (`renameat2` with `RENAME_EXCHANGE`). An import cut short continues where it was instead of starting again empty.
4. **A phone as a key.** Pairing makes a passkey on your phone. Each unlock asks the phone for a secret only it can produce (the FIDO2 PRF extension), and that secret decrypts the vault password. Nothing stored on the post can do it alone.
5. **Face recognition in pure Rust.** The ONNX models run inside Sauron, with no Python or OpenCV. If something else changes your saved face, Sauron deletes the saved password, turns face unlock off and tells you.
6. **Secrets that stay in memory.** Sauron turns off core dumps and `ptrace` as it starts, so your other programs can't read its memory. Passwords reach `gocryptfs` through a pipe, never on a command line, and are wiped after use.
7. **Updates that can fail safely.** A new version is verified and test-started before the swap. If it doesn't start, the old one stays. The signature also covers the build number, so nobody can feed you an older release.
