//! Fetches the official VB-Cable driver pack from vb-audio.com and starts its setup when the user asks.
//! The setup is only started if its Authenticode signature is valid and was issued to VB-Audio's author;
//! Windows then asks the user for permission (UAC) and the setup itself installs the driver.

use crate::net::{self, As, Cancel};
use crate::updater::unzip;
use std::path::Path;
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::{ERROR_CANCELLED, HWND};
use windows::Win32::Security::Cryptography::{CertGetNameStringW, CERT_NAME_SIMPLE_DISPLAY_TYPE};
use windows::Win32::Security::WinTrust::*;
use windows::Win32::UI::Shell::{ShellExecuteExW, SHELLEXECUTEINFOW};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

pub const HOME_PAGE: &str = "https://vb-audio.com/Cable/";
const SIGNER: &str = "BUREL VINCENT";

/// Returns false when the user refused the permission prompt.
pub fn download_and_run(progress: &dyn Fn(f32)) -> Result<bool, String> {
    let folder = std::env::temp_dir().join("VoxForge").join("VBCable");
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    let zip = folder.join("pack.zip");
    let fetch = |pack: u32| {
        let url = format!("https://download.vb-audio.com/Download_CABLE/VBCABLE_Driver_Pack{pack}.zip");
        let mut response = net::open(&url, As::App)?;
        net::check_status(&response)?;
        net::save(&mut response, &zip, 100 << 20, &Cancel::default(), progress)
    };
    if ![45, 44, 43].into_iter().any(|pack| fetch(pack).is_ok()) {
        return Err("Téléchargement impossible depuis vb-audio.com.".into());
    }
    let pack = folder.join("pack");
    unzip(&zip, &pack)?;
    let setup = pack.join("VBCABLE_Setup_x64.exe");
    if !setup.is_file() {
        return Err("Installeur introuvable dans le paquet VB-Cable.".into());
    }
    if !signer(&setup).is_some_and(|name| name.to_uppercase().contains(SIGNER)) {
        return Err("La signature de l'installeur VB-Cable n'est pas valide : il n'a pas été lancé.".into());
    }

    let (file, directory) = (HSTRING::from(setup.as_path()), HSTRING::from(pack.as_path()));
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        lpVerb: w!("runas"), // the setup must run elevated; Windows shows its own permission prompt
        lpFile: PCWSTR(file.as_ptr()),
        lpDirectory: PCWSTR(directory.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    match unsafe { ShellExecuteExW(&mut info) } {
        Ok(()) => Ok(true),
        Err(e) if e.code() == ERROR_CANCELLED.to_hresult() => Ok(false),
        Err(e) => Err(e.message()),
    }
}

/// Who signed a program, if Windows finds the signature valid.
fn signer(file: &Path) -> Option<String> {
    let path = HSTRING::from(file);
    let mut target = WINTRUST_FILE_INFO {
        cbStruct: size_of::<WINTRUST_FILE_INFO>() as u32,
        pcwszFilePath: PCWSTR(path.as_ptr()),
        ..Default::default()
    };
    let mut data = WINTRUST_DATA {
        cbStruct: size_of::<WINTRUST_DATA>() as u32,
        dwUIChoice: WTD_UI_NONE,
        fdwRevocationChecks: WTD_REVOKE_NONE,
        dwUnionChoice: WTD_CHOICE_FILE,
        Anonymous: WINTRUST_DATA_0 { pFile: &mut target },
        dwStateAction: WTD_STATEACTION_VERIFY,
        dwProvFlags: WTD_REVOCATION_CHECK_NONE,
        ..Default::default()
    };
    let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    unsafe {
        let valid = WinVerifyTrust(HWND::default(), &mut action, &mut data as *mut _ as _) == 0;
        let name = valid.then(|| signer_name(&data)).flatten();
        data.dwStateAction = WTD_STATEACTION_CLOSE;
        WinVerifyTrust(HWND::default(), &mut action, &mut data as *mut _ as _);
        name
    }
}

unsafe fn signer_name(data: &WINTRUST_DATA) -> Option<String> {
    let provider = WTHelperProvDataFromStateData(data.hWVTStateData);
    if provider.is_null() {
        return None;
    }
    let signer = WTHelperGetProvSignerFromChain(provider, 0, false, 0).as_ref()?;
    let certificate = signer.pasCertChain.as_ref().filter(|_| signer.csCertChain > 0)?;
    let mut name = [0u16; 256];
    let length = CertGetNameStringW(certificate.pCert, CERT_NAME_SIMPLE_DISPLAY_TYPE, 0, None, Some(&mut name));
    Some(String::from_utf16_lossy(&name[..(length as usize).saturating_sub(1)]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_signatures() {
        assert!(signer(&std::env::current_exe().unwrap()).is_none());
        // Signed inside the file itself, like the VB-Cable setup.
        let edge = Path::new(r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe");
        if edge.exists() {
            assert_eq!(signer(edge).as_deref(), Some("Microsoft Corporation"));
        }
    }
}
