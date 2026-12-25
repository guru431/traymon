//! Use the same writer mutex and displaced-file check as Config.cs.
use std::{fs, io, os::windows::ffi::OsStrExt, path::Path, ptr::null};
use windows_sys::Win32::{
    Foundation::*, Security::Cryptography::*, Storage::FileSystem::*, System::Threading::*,
};

pub struct Lock(HANDLE);
impl Drop for Lock {
    fn drop(&mut self) {
        unsafe {
            ReleaseMutex(self.0);
            CloseHandle(self.0);
        }
    }
}
pub fn lock(path: &Path) -> io::Result<Lock> {
    let id = path.to_string_lossy().to_uppercase();
    let mut hash = [0; 32];
    unsafe {
        if BCryptHash(
            BCRYPT_SHA256_ALG_HANDLE,
            null(),
            0,
            id.as_ptr(),
            id.len() as u32,
            hash.as_mut_ptr(),
            32,
        ) != 0
        {
            return Err(io::Error::other("SHA-256"));
        }
        let key: String = hash.iter().map(|b| format!("{b:02X}")).collect();
        let name = crate::wide(&format!(r"Global\TrayMon.Settings.{key}"));
        let h = CreateMutexW(null(), 0, name.as_ptr());
        if h.is_null() {
            return Err(io::Error::last_os_error());
        }
        match WaitForSingleObject(h, 1000) {
            WAIT_OBJECT_0 | WAIT_ABANDONED => Ok(Lock(h)),
            _ => {
                CloseHandle(h);
                Err(io::ErrorKind::WouldBlock.into())
            }
        }
    }
}
fn wide(p: &Path) -> Vec<u16> {
    p.as_os_str().encode_wide().chain([0]).collect()
}
pub fn move_new(src: &Path, dst: &Path) -> io::Result<()> {
    if unsafe { MoveFileW(wide(src).as_ptr(), wide(dst).as_ptr()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}
fn replace(src: &Path, dst: &Path, backup: &Path) -> io::Result<()> {
    if backup.try_exists()? {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    if unsafe {
        ReplaceFileW(
            wide(dst).as_ptr(),
            wide(src).as_ptr(),
            wide(backup).as_ptr(),
            0,
            null(),
            null(),
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}
pub fn publish(src: &Path, dst: &Path, baseline: Option<&[u8]>, written: &[u8]) -> io::Result<()> {
    let Some(prior) = baseline else {
        return move_new(src, dst).map_err(|e| {
            if e.kind() == io::ErrorKind::AlreadyExists {
                io::ErrorKind::WouldBlock.into()
            } else {
                e
            }
        });
    };
    let conflict = src.with_extension("conflict");
    replace(src, dst, &conflict)?;
    if fs::read(&conflict)? == prior {
        let _ = fs::remove_file(conflict);
        return Ok(());
    }
    // A non-cooperating editor changed the file between the comparison and ReplaceFile.
    if fs::read(dst)? == written {
        let rollback = src.with_extension("rollback");
        replace(&conflict, dst, &rollback)?;
        if fs::read(&rollback)? == written {
            let _ = fs::remove_file(rollback);
            return Err(io::ErrorKind::WouldBlock.into());
        }
    }
    Err(io::Error::other(
        "Конфликт версий TrayMon.json. Проверьте копии .conflict и .rollback.",
    ))
}

#[test]
fn racing_editor_is_restored() {
    let path = std::env::temp_dir().join(format!("traymon-{}-race.json", std::process::id()));
    let tmp = path.with_extension("json.tmp");
    fs::write(&path, "editor").unwrap();
    fs::write(&tmp, "local").unwrap();
    let error = publish(&tmp, &path, Some(b"baseline"), b"local").unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
    assert_eq!(fs::read(&path).unwrap(), b"editor");
    fs::remove_file(path).unwrap();
}
