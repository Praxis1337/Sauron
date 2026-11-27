use super::*;

pub(in crate::vault) fn finish_password_change(p: &AppPaths) -> Result<()> {
    let pending = p.vault_dir.join(".password-change");
    if !pending.try_exists().map_err(err)? {
        return Ok(());
    }
    for entry in fs::read_dir(&pending).map_err(err)? {
        let entry = entry.map_err(err)?;
        let name = entry.file_name();
        let id = name.to_str().ok_or("Invalid password change record")?;
        if !id
            .strip_prefix("sg-")
            .is_some_and(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            || !entry.file_type().map_err(err)?.is_file()
        {
            return Err("Invalid password change record".into());
        }
        let cipher = p.vault_dir.join(id).join("cipher");
        fs::rename(entry.path(), cipher.join("gocryptfs.conf")).map_err(err)?;
        sync_dir(&cipher)?;
        sync_dir(&pending)?;
    }
    fs::remove_dir(pending).map_err(err)?;
    sync_dir(&p.vault_dir)
}

pub(in crate::vault) fn rewrap_copy(
    p: &AppPaths,
    path: &Path,
    program: &Path,
    work: &Path,
    old: &str,
    new: &str,
) -> Result<PathBuf> {
    let config = work.join("gocryptfs.conf");
    fs::copy(store(p, path).join("cipher/gocryptfs.conf"), &config).map_err(err)?;
    let mut child = crate::tools::hardened(program)
        .args(["-q", "-passwd"])
        .arg(work)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(err)?;
    let write = {
        let mut pipe = child.stdin.take().unwrap();
        writeln!(pipe, "{old}").and_then(|_| writeln!(pipe, "{new}"))
    };
    if !child.wait().map_err(err)?.success() {
        return Err(format!(
            "Could not verify the password for {}. Check the current password.",
            path.display()
        ));
    }
    write.map_err(err)?;
    Ok(config)
}

pub fn change_password(p: &AppPaths, old: &str, new: &str) -> Result<()> {
    for password in [old, new] {
        if password.is_empty()
            || password.len() > 1023
            || password.bytes().any(|b| matches!(b, 0 | 10 | 13))
        {
            return Err("Enter single-line passwords of up to 1023 bytes.".into());
        }
    }
    let _lock = operation_lock(p)?;
    let paths = registered(p)?;
    if paths.is_empty() || legacy_count(p)? > 0 {
        return Err("Complete directory encryption setup and any legacy recovery first.".into());
    }
    let program = gocryptfs_path(p)?;
    let stage = Temp::new(&p.vault_dir)?;
    let prepared = stage.0.join("prepared");
    mkdir(&prepared)?;
    for path in paths {
        let work = Temp::new(&stage.0)?;
        let config = rewrap_copy(p, &path, &program, &work.0, old, new)?;
        File::open(&config)
            .and_then(|f| f.sync_all())
            .map_err(err)?;
        fs::rename(config, prepared.join(id(&path))).map_err(err)?;
    }
    sync_dir(&prepared)?;
    move_new(&prepared, &p.vault_dir.join(".password-change"))?;
    sync_dir(&p.vault_dir)?;
    finish_password_change(p)
}
