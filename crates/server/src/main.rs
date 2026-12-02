//! Kuluraamat server: axum API + sissepakutud veebivaade.

use std::path::PathBuf;
use std::sync::Arc;

use kuluraamat_core::{household, profiles};
use kuluraamat_server::api;

fn default_data_dir() -> PathBuf {
    dirs::data_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("kuluraamat")
}

fn parse_args() -> (u16, PathBuf) {
    let mut port: u16 = 8765;
    let mut data_dir = default_data_dir();
    let mut args = std::env::args().skip(1);

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--port" | "-p" => {
                if let Some(value) = args.next() {
                    port = value.parse().unwrap_or(port);
                }
            }
            "--data-dir" | "-d" => {
                if let Some(value) = args.next() {
                    data_dir = PathBuf::from(value);
                }
            }
            "--help" | "-h" => {
                println!(
                    "Kuluraamat server\n\n\
                     Kasutus: kuluraamat-server [--port 8765] [--data-dir KAUST]\n\n\
                     Vaikimisi andmed: {}",
                    default_data_dir().display()
                );
                std::process::exit(0);
            }
            other => {
                eprintln!("Tundmatu argument: {other}");
                std::process::exit(2);
            }
        }
    }

    (port, data_dir)
}

#[tokio::main]
async fn main() {
    let (port, data_dir) = parse_args();
    if let Err(error) = std::fs::create_dir_all(&data_dir) {
        eprintln!("Andmekausta ei saa luua: {error}");
        std::process::exit(1);
    }

    if let Err(error) = profiles::ensure_default(&data_dir) {
        eprintln!("Profiili loomine ebaõnnestus: {error}");
        std::process::exit(1);
    }
    if let Err(error) = household::union_categories(&data_dir) {
        eprintln!("Kategooriate ühendamine ebaõnnestus: {error}");
    }
    if let Err(error) = household::sync_family_names(&data_dir, false) {
        eprintln!("Pereliikmete nimede sünkroonimine ebaõnnestus: {error}");
    }

    let state = api::AppState {
        root: Arc::new(data_dir.clone()),
    };
    let app = api::router(state);
    let address = std::net::SocketAddr::from(([127, 0, 0, 1], port));

    let listener = match tokio::net::TcpListener::bind(address).await {
        Ok(listener) => listener,
        Err(error) => {
            eprintln!("Pordi {port} avamine ebaõnnestus: {error}");
            std::process::exit(1);
        }
    };

    println!("Kuluraamat: http://127.0.0.1:{port}");
    println!("Andmed:    {}", data_dir.display());

    if let Err(error) = axum::serve(listener, app).await {
        eprintln!("Serveri viga: {error}");
        std::process::exit(1);
    }
}
