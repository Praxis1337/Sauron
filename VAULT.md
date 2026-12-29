# Encrypted directories

Sauron uses gocryptfs in forward mode. Each enrolled folder has its own cipher directory. A folder such as ~/Private stays at its original path. Unlocking mounts its plaintext view. Locking performs a normal FUSE unmount. Changes made through the mount are encrypted as you work.

On any x86-64 distribution, **Settings → Encryption → Install** downloads the official gocryptfs 2.7.0 static release (from Sauron's mirror first, GitHub second). The tarball's GPG signature was checked against the gocryptfs signing key before it was pinned in assets/gocryptfs.tsv; Sauron accepts only that exact tarball (SHA-256 and size), extracts only the gocryptfs executable, checks its own SHA-256, checks that it reports version 2.7.0, and installs it at ~/.local/share/sauron/bin/gocryptfs. If you have encrypted folders or are setting them up, Sauron installs it on its own whenever the copy it would use is missing or older (a system /usr/bin/gocryptfs 1.8.0 on Ubuntu 22.04, say); the per-user copy takes precedence. Updating replaces the executable atomically: mounted folders keep running on the old one until they are locked. gocryptfs 2.7.0 opens vaults made by 1.8.0 and later. Where the pinned copy can't be installed (offline, or not x86-64), Sauron uses /usr/bin/gocryptfs; 1.8.0 still works, without the faster kernel cache that needs 2.0. The Linux host needs /usr/bin/rsync, a usable /dev/fuse, and fusermount3 or fusermount. The Rust build remains offline. gocryptfs is an external runtime dependency. Include the entire private vault storage directory, including each cipher/gocryptfs.conf, in your encrypted backups.

## First import

Close applications using the selected folder, keep writers stopped through import, and add the directories in setup, enter and confirm the directory password, then confirm the import. Use the same vault passphrase when adding more folders. Sauron passes the secret through a pipe. It copies the source into a private mounted view, syncs it, remounts the encrypted data and checks the directory using rsync checksum and metadata comparison. After verification it exchanges the original directory with an empty mount point. The original inode and its data remain in a private sibling backup directory. Sauron refuses to start while any program has files open in the folder, because what it wrote after the copy would be lost.

Unlock the vault and inspect the mounted files before deciding whether to delete the plaintext backup yourself. The Vault page says a normal copy is still there, with **Show** and **Delete…**. During this period a plaintext copy exists on disk. Logging out does not lock the directories for you; a mount may stay active depending on session cleanup. Use **Lock all** when you want to verify the plaintext views have closed. Files placed in the empty folder while locked stop it from unlocking: Sauron offers **Delete them…**, which asks for your password and deletes only those stray files (move them elsewhere first if you need them: **Show in Files** opens the folder), then unlocks that folder.

## One item at a time

Each folder, and each browser with its profile folders, is its own item. In the Vault page, select a locked item and unlock it with your phone, face or password: only that item opens, and the password sheet says so. **Unlock all** opens everything, like the prompt at startup. **Lock <item>** locks one item and **Lock all** locks everything; a browser locks again by itself when it closes. Opening a locked browser from the app menu unlocks only that browser, and Share unlocks only its own folder.

Adding folders never relocks the others: the setup guide and **Encrypt folder…** check your password against every encrypted folder, then encrypt and open only the new ones. A browser you have open stays open, and locked items don't need unlocking first.

If the process is interrupted, leave both the cipher directory and the original folder in place. Retry the operation. If the folder was already emptied into its local-disk backup when it stopped, retrying picks up from that backup; it never starts over with an empty folder. Sauron tells you at its next start which folder it was and where its files are, and on which computer. Registered imports verify the recorded directory identities before completing the exchange; if the folder changed since it was copied, unlocking it brings the encrypted copy up to date first. A pre-registration interruption can leave a private .import-* working directory in vault storage; review it separately. An unsuccessful import leaves the original data available. Never recursively delete a staging directory with a mounted view.

## Deleted folders

A locked folder looks like an empty directory, so it is easy to delete by accident. Its encrypted files live in vault storage, not in the folder, so they are not lost. Sauron notices within a couple of seconds (and at every start) and recreates the folder, along with any parent folders deleted with it, then notes it in the activity feed. Unlock as usual to open the files again. To stop protecting a folder, use Remove encryption instead of deleting it.

## Directory password

Settings skips the download when Sauron finds its user-installed or system gocryptfs. The setup prompt applies the password when you enroll the first directories. **Settings → Encryption → Change…** uses the current password to rewrap the keys for all enrolled directories. Refresh your encrypted backups after a change. Older backups still use their original passwords.

A forgotten password cannot be recovered by Sauron. Upstream gocryptfs supports recovery with a previously saved master key for the corresponding cipher directory. To start over without the password, use **Erase vault** (see below), which deletes the encrypted files.

## Earlier Sauron archives

Unlocking with an old manifest present runs the previous format's recovery reader. Wrong passwords and failed integrity checks preserve the encrypted recovery files. Successful legacy restoration follows the old archive cleanup policy. Use Protect and lock separately to import the recovered folders into gocryptfs.

## Live check

On a FUSE-enabled workstation, run the disposable round-trip regression:

    cargo test --offline --test integration m1_vault::real_mount_same_path_roundtrip -- --ignored --nocapture

The test exercises import, wrong-password rejection, unlocking at the original path, a write through the mount, busy-unmount refusal and reopening after lock. It prints its temporary directory for recovery if interrupted.

## Review the original backup and remove encryption

After setup, use **Show** on the Vault page's notice to inspect the original files in your file manager. This hidden sibling folder is an unencrypted snapshot from setup. After checking the current files in the unlocked directory, copy the snapshot to your backup destination or delete the snapshot in your file manager. A copy moved to the trash stays readable until you empty it.

Choose **More → Remove encryption…** on an item, or **Settings → Encryption → Stop encrypting → Some of them** to pick several, and enter your current password. Every other item stays encrypted, open or locked as it was. Close applications using that directory first. Sauron restores the current encrypted contents at the original path, checks the restored files, removes the selection from settings and deletes that directory’s cipher storage. Each directory can be removed independently. Any retained first-import backup stays at the path displayed by Sauron.

Sauron estimates the space and file entries for all new selections on the cipher filesystem before starting an import. Removal checks the filesystem containing the original folder because the verified plaintext copy must fit alongside the encrypted data. Available space can change during a copy, and account quotas can be lower than the filesystem estimate.

If a removal is interrupted, select **Remove encryption** again. If it reports an existing private restore folder from an interrupted copy, move that folder to a private location and retry. It can contain plaintext. Once the copy is verified and recorded, Sauron can resume the exchange and cleanup.

## Reset the vault

**Settings → Encryption → Stop encrypting** has two ways to start over:

- **All of them** needs your current password. It runs Remove encryption for every enrolled folder in turn, so each folder is restored at its original path and checked before its encrypted storage is deleted. It then clears the folder list and the saved face-unlock password. The password is checked on the first folder before anything changes. If it stops part-way, the message says how many folders were already restored; fix the problem and run it again to finish the rest. Leave enough free space for a full copy.
- **I forgot my password** erases the vault. After you type ERASE, it moves the whole vault storage aside and deletes it, clears the folder list and the saved face-unlock password. The encrypted files are gone for good. Each protected folder stays at its path but is empty. Original backups from setup are not touched. Sauron refuses to erase while any folder is unlocked, because its files are readable at that moment: copy them elsewhere, or use Remove all encryption. You can also reach it from **Forgot password?** in the unlock dialog.

## Face unlock

Open **Settings → Encryption** and choose **Set up…** beside **Face** and look at the infrared camera. You can enroll before creating any encrypted directories. Once your directories are set up, enter your current directory password and select **Turn on**. The same place says whether face unlock is on, and asks for the password only when you change something. You can also reach setup from the unlock dialog. If a face is already enrolled, you can go straight to enabling face unlock.

Face unlock runs entirely inside Sauron: no Python, OpenCV or other packages are needed. It uses two recognition models from InsightFace (SCRFD to find the face, ArcFace to recognise it), which InsightFace shares for non-commercial use. The first time you enroll, Sauron downloads them once into `~/.local/share/sauron-face/models`, from Sauron's own download server and, if that fails, from where they were first published. Each file must match the SHA-256 built into Sauron, which is part of the signed release; anything else is discarded. Models already in that folder are reused when they match. Face profiles enrolled with earlier versions keep working with OpenCV's older models (YuNet and SFace); the Vault page then offers **Enroll your face again**, to use the new ones.

At startup or on the Vault page, choose **Use face** and look at the camera; **Use password** goes back to typing it, at any moment. A successful camera check lets Sauron retrieve your saved password from the desktop Secret Service keyring (GNOME Keyring, KWallet and other Secret Service providers). If your login keyring is locked (for example after an intra password change, when it still has the old password), Sauron doesn't start the camera or open a system dialog: it says so and asks for your directory password. **Fix face unlock…** then asks whether you know the previous password. If you do, **Unlock…** opens the system dialog and nothing is lost; if it isn't answered within two minutes, Sauron stops waiting. If you don't, choose **I don't know it**: after a warning and your directory password, **Reset keyring** renames `~/.local/share/keyrings/login.keyring` to a dated backup (never deleting it) and starts face unlock over. Log out and back in to get a new keyring with your current password. Other apps' passwords stay in the old one, so browsers may sign you out and lose saved passwords. Other applications with access to your unlocked keyring may also read the saved credential. This option is for convenience within your signed-in account.

Use your ordinary directory password whenever the camera or keyring is unavailable. Adding or removing protected folders keeps face unlock working (Sauron updates it with the password you used); run face setup again after changing the face profile or the directory password. If you turn face unlock on after restarting Sauron, it may ask you to enroll again first: it can only vouch for a face it has just saved or that is tied to your saved password. Phone unlock has to be paired again after the folder set changes, and Sauron tells you when. To replace your face profile, choose **Forget my face** and confirm. Sauron deletes the local profile and clears its saved keyring password. You can then enroll again. If the keyring can't be opened any more (for example after your login keyring was reset), **Forget my face** fails too: choose **Not working?** in the face unlock settings and enter your folder password. It deletes only Sauron's own keyring. **Turn it off** removes the Sauron credential from the default keyring and keeps your independently enrolled camera profile.

While it runs, Sauron also watches your saved face. If something other than Sauron changes or deletes it, face unlock goes off at once, the password saved for it is deleted, and Sauron tells you: **Your saved face was changed**. It may have been a program, a person, a restored backup or a damaged file; Sauron can't tell which. If you don't know why, lock your folders, change your folder password, then enroll your face again. This can't stop a program that already reads your unlocked keyring, since the saved password is in there too.
