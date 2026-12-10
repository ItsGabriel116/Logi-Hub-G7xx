//! Windows: embute o ícone no logihub.exe (e, portanto, nas cópias por função, veja roles.rs).
//! Só o ícone: sem informação de versão, para o Gerenciador de Tarefas continuar mostrando o nome do
//! arquivo (logihub-luzes.exe, logihub-bluevoice.exe, logihub-dpi.exe) e não uma descrição igual para todos.
fn main() {
    println!("cargo:rerun-if-changed=logihub.rc");
    println!("cargo:rerun-if-changed=assets/logihub.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        // Falhar aqui não deve impedir a compilação: o programa só ficaria sem ícone.
        let _ = embed_resource::compile("logihub.rc", embed_resource::NONE);
    }
}
