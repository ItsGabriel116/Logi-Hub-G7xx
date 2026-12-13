//! Acesso nativo ao Windows: início com o Windows (chave `Run`), processos, instância única e console.
//!
//! Antes cada módulo chamava `reg.exe`, `tasklist` e `taskkill` e interpretava o texto da saída (que muda
//! com o idioma do Windows). Aqui tudo passa pela API do sistema: o registro pelo crate `winreg` e os
//! processos por `windows-sys`. Fora do Windows as funções existem, mas não fazem nada (ou falham com uma
//! mensagem), para o resto do código compilar e ser testado em qualquer sistema.

/// Entradas de `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`.
pub mod autorun {
    /// Caminho da chave dentro de `HKEY_CURRENT_USER`.
    pub const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

    /// A linha de comando gravada no valor `name`, ou `None` se não existe (ou está vazia).
    #[cfg(windows)]
    pub fn get(name: &str) -> Option<String> {
        use winreg::{enums::HKEY_CURRENT_USER, RegKey};
        let key = RegKey::predef(HKEY_CURRENT_USER).open_subkey(RUN_KEY).ok()?;
        let value: String = key.get_value(name).ok()?;
        let value = value.trim();
        (!value.is_empty()).then(|| value.to_string())
    }

    /// Grava (ou troca) o valor `name` com a linha de comando `command`.
    #[cfg(windows)]
    pub fn set(name: &str, command: &str) -> Result<(), String> {
        use winreg::{enums::HKEY_CURRENT_USER, RegKey};
        let (key, _) = RegKey::predef(HKEY_CURRENT_USER)
            .create_subkey(RUN_KEY)
            .map_err(|e| format!("não foi possível abrir o registro: {e}"))?;
        key.set_value(name, &command)
            .map_err(|e| format!("não foi possível gravar no registro: {e}"))
    }

    /// Remove o valor `name`. `Ok(false)` se ele não existia.
    #[cfg(windows)]
    pub fn remove(name: &str) -> Result<bool, String> {
        use std::io::ErrorKind;
        use winreg::{
            enums::{HKEY_CURRENT_USER, KEY_SET_VALUE},
            RegKey,
        };
        let key = match RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags(RUN_KEY, KEY_SET_VALUE) {
            Ok(key) => key,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(false),
            Err(e) => return Err(format!("não foi possível abrir o registro: {e}")),
        };
        match key.delete_value(name) {
            Ok(()) => Ok(true),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
            Err(e) => Err(format!("não foi possível remover do registro: {e}")),
        }
    }

    #[cfg(not(windows))]
    pub fn get(_name: &str) -> Option<String> {
        None
    }

    #[cfg(not(windows))]
    pub fn set(_name: &str, _command: &str) -> Result<(), String> {
        Err("o início com o Windows só existe no Windows".into())
    }

    #[cfg(not(windows))]
    pub fn remove(_name: &str) -> Result<bool, String> {
        Ok(false)
    }
}

/// Consulta e encerramento de processos pelo PID.
pub mod process {
    /// `C:\x\logihub-luzes.exe` → `logihub-luzes.exe` (aceita `\` e `/`, para funcionar em qualquer sistema).
    pub fn file_name(path: &str) -> &str {
        path.trim().rsplit(['\\', '/']).next().unwrap_or("")
    }

    /// O caminho (ou nome) do executável é o `logihub.exe` ou uma das cópias por função (veja `roles`)?
    /// Só então o PID de um arquivo `.pid` é encerrado, para nunca matar um processo de outro programa
    /// que tenha reaproveitado o número.
    pub fn is_logihub_image(path: &str) -> bool {
        crate::roles::is_logihub_name(file_name(path))
    }

    /// Caminho completo do executável do processo `pid`, ou `None` se ele não existe (ou não pode ser lido).
    #[cfg(windows)]
    pub fn image_name(pid: u32) -> Option<String> {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Threading::{
            OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
        };
        // SAFETY: o handle é fechado antes de sair; o buffer tem o tamanho informado em `len`.
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if handle.is_null() {
                return None;
            }
            let mut buf = [0u16; 1024];
            let mut len = buf.len() as u32;
            let ok = QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut len);
            CloseHandle(handle);
            (ok != 0).then(|| String::from_utf16_lossy(&buf[..len as usize]))
        }
    }

    /// Encerra o processo `pid` e espera até 5 s ele sair de fato.
    #[cfg(windows)]
    pub fn terminate(pid: u32) -> Result<(), String> {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Threading::{OpenProcess, TerminateProcess, WaitForSingleObject, PROCESS_TERMINATE};
        const SYNCHRONIZE: u32 = 0x0010_0000;
        // SAFETY: o handle é fechado antes de sair.
        unsafe {
            let handle = OpenProcess(PROCESS_TERMINATE | SYNCHRONIZE, 0, pid);
            if handle.is_null() {
                return Err(format!("sem acesso ao processo: {}", std::io::Error::last_os_error()));
            }
            let ok = TerminateProcess(handle, 1);
            let error = std::io::Error::last_os_error();
            if ok != 0 {
                WaitForSingleObject(handle, 5000);
            }
            CloseHandle(handle);
            if ok == 0 {
                return Err(error.to_string());
            }
        }
        Ok(())
    }

    /// Espera até `timeout_ms` o processo `pid` terminar. `true` se ele já terminou (ou não existe).
    #[cfg(windows)]
    pub fn wait_exit(pid: u32, timeout_ms: u32) -> bool {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Threading::{OpenProcess, WaitForSingleObject};
        const SYNCHRONIZE: u32 = 0x0010_0000;
        // SAFETY: o handle é fechado antes de sair.
        unsafe {
            let handle = OpenProcess(SYNCHRONIZE, 0, pid);
            if handle.is_null() {
                return true; // já não existe
            }
            let waited = WaitForSingleObject(handle, timeout_ms);
            CloseHandle(handle);
            waited == 0 // WAIT_OBJECT_0
        }
    }

    #[cfg(not(windows))]
    pub fn wait_exit(_pid: u32, _timeout_ms: u32) -> bool {
        true
    }

    #[cfg(not(windows))]
    pub fn image_name(_pid: u32) -> Option<String> {
        None
    }

    #[cfg(not(windows))]
    pub fn terminate(_pid: u32) -> Result<(), String> {
        Err("encerrar processos só é suportado no Windows".into())
    }
}

/// Instância única por nome (mutex nomeado do Windows) e controle do console.
#[cfg(windows)]
mod native {
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS};
    use windows_sys::Win32::System::Console::FreeConsole;
    use windows_sys::Win32::System::Threading::{CreateMutexW, OpenMutexW};

    const SYNCHRONIZE: u32 = 0x0010_0000;

    fn mutex_name(instance: &str) -> Vec<u16> {
        format!("Local\\{instance}\0").encode_utf16().collect()
    }

    pub fn single_instance(instance: &str) -> bool {
        let name = mutex_name(instance);
        // SAFETY: `name` termina em zero; o handle fica aberto até o processo sair (é isso que segura o mutex).
        unsafe {
            let handle = CreateMutexW(std::ptr::null(), 0, name.as_ptr());
            !handle.is_null() && GetLastError() != ERROR_ALREADY_EXISTS
        }
    }

    pub fn is_running(instance: &str) -> bool {
        let name = mutex_name(instance);
        // SAFETY: `name` termina em zero; o handle aberto é fechado logo em seguida.
        unsafe {
            let handle = OpenMutexW(SYNCHRONIZE, 0, name.as_ptr());
            if handle.is_null() {
                return false;
            }
            CloseHandle(handle);
        }
        true
    }

    pub fn hide_console() {
        // SAFETY: sem argumentos; só desanexa o console do processo.
        unsafe {
            FreeConsole();
        }
    }
}

#[cfg(not(windows))]
mod native {
    pub fn single_instance(_instance: &str) -> bool {
        true
    }
    pub fn is_running(_instance: &str) -> bool {
        false
    }
    pub fn hide_console() {}
}

/// Tenta ser a única instância `instance` (o mutex vale até o processo sair).
pub fn single_instance(instance: &str) -> bool {
    native::single_instance(instance)
}

/// Há outro processo segurando o mutex `instance` (o mesmo de [`single_instance`])?
pub fn is_running(instance: &str) -> bool {
    native::is_running(instance)
}

/// Desanexa o console do processo (para os modos em segundo plano).
pub fn hide_console() {
    native::hide_console()
}

#[cfg(test)]
mod tests {
    use super::process::{file_name, is_logihub_image};

    #[test]
    fn extracts_the_file_name_from_windows_and_unix_paths() {
        assert_eq!(file_name(r"C:\Program Files\Logi Hub\logihub-luzes.exe"), "logihub-luzes.exe");
        assert_eq!(file_name("/opt/x/logihub.exe"), "logihub.exe");
        assert_eq!(file_name("logihub.exe"), "logihub.exe");
        assert_eq!(file_name(""), "");
    }

    #[test]
    fn only_logihub_images_count_as_logihub() {
        assert!(is_logihub_image(r"C:\x\logihub.exe"));
        assert!(is_logihub_image(r"C:\x\LOGIHUB.EXE"));
        assert!(is_logihub_image(r"C:\x\logihub-luzes.exe"));
        assert!(is_logihub_image(r"C:\x\logihub-bluevoice.exe"));
        assert!(is_logihub_image(r"C:\x\logihub-dpi.exe"));
        assert!(is_logihub_image(r"C:\x\logihub-hub.exe"));
        assert!(!is_logihub_image(r"C:\x\logihub-desktop.exe"));
        assert!(!is_logihub_image(r"C:\Windows\chrome.exe"));
        assert!(!is_logihub_image(""));
    }

    #[test]
    fn autorun_is_inert_outside_windows() {
        #[cfg(not(windows))]
        {
            use super::autorun;
            assert_eq!(autorun::get("logihub-watch"), None);
            assert_eq!(autorun::remove("logihub-watch"), Ok(false));
            assert!(autorun::set("logihub-watch", "x").is_err());
        }
    }
}
