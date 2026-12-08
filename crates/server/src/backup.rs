//! Backup completo: um .zip com todas as tabelas do banco (contas, mensagens, fotos, anexos,
//! cargos, configurações...) e a volta dele. Só o Dono supremo baixa ou importa.
//!
//! Cada tabela vai como `COPY ... (FORMAT binary)` num arquivo do zip. Tudo passa por um arquivo
//! temporário em pedaços: o servidor roda com pouca memória.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{Read, Seek, Write};
use std::path::{Path, PathBuf};

use axum::{
    body::Body,
    extract::{DefaultBodyLimit, State},
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use sqlx::{PgConnection, PgPool};
use zip::{write::SimpleFileOptions, ZipArchive, ZipWriter};

use crate::api::supreme_id;
use crate::app::{now_ms, AppError, AppResult, AppState};
use crate::audit;
use crate::auth::Auth;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/admin/backup", get(download))
        .route("/admin/backup/import", post(upload).layer(DefaultBodyLimit::disable()))
}

const FORMAT: u32 = 1;
const MANIFEST: &str = "manifesto.json";

#[derive(Serialize, Deserialize)]
struct Manifest {
    format: u32,
    server_version: String,
    created_at: i64,
    /// Última migration do banco copiado.
    schema: i64,
    tables: Vec<Table>,
    sequences: Vec<(String, i64)>,
}

#[derive(Serialize, Deserialize, Clone)]
struct Table {
    name: String,
    columns: Vec<String>,
}

fn broken<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
}

fn quoted(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

fn column_list(t: &Table) -> String {
    t.columns.iter().map(|c| quoted(c)).collect::<Vec<_>>().join(", ")
}

/// Tabelas do banco com as colunas que dá para gravar (as geradas são recalculadas sozinhas).
async fn tables(db: &mut PgConnection) -> Result<Vec<Table>, String> {
    let rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT table_name::text, column_name::text FROM information_schema.columns \
         WHERE table_schema = 'public' AND is_generated = 'NEVER' AND table_name <> '_sqlx_migrations' \
           AND table_name IN (SELECT tablename FROM pg_tables WHERE schemaname = 'public') \
         ORDER BY table_name, ordinal_position",
    )
    .fetch_all(db)
    .await
    .map_err(broken)?;
    let mut out: Vec<Table> = Vec::new();
    for (name, column) in rows {
        match out.last_mut() {
            Some(t) if t.name == name => t.columns.push(column),
            _ => out.push(Table { name, columns: vec![column] }),
        }
    }
    Ok(out)
}

async fn schema_version(db: &mut PgConnection) -> Result<i64, String> {
    let (v,): (i64,) = sqlx::query_as("SELECT coalesce(max(version), 0) FROM _sqlx_migrations").fetch_one(db).await.map_err(broken)?;
    Ok(v)
}

/// Grava o banco inteiro em `path`. Uma transação só: o retrato é de um único instante.
async fn export_to(db: &PgPool, path: &Path) -> Result<(), String> {
    let mut tx = db.begin().await.map_err(broken)?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY").execute(&mut *tx).await.map_err(broken)?;
    let tables = tables(&mut tx).await?;
    let sequences: Vec<(String, i64)> = sqlx::query_as(
        "SELECT sequencename::text, last_value FROM pg_sequences WHERE schemaname = 'public' AND last_value IS NOT NULL",
    )
    .fetch_all(&mut *tx)
    .await
    .map_err(broken)?;
    let manifest = Manifest {
        format: FORMAT,
        server_version: env!("CARGO_PKG_VERSION").into(),
        created_at: now_ms(),
        schema: schema_version(&mut tx).await?,
        tables: tables.clone(),
        sequences,
    };
    let mut zip = ZipWriter::new(File::create(path).map_err(broken)?);
    let options = SimpleFileOptions::default().large_file(true);
    zip.start_file(MANIFEST, options).map_err(broken)?;
    zip.write_all(&serde_json::to_vec(&manifest).map_err(broken)?).map_err(broken)?;
    for t in &tables {
        zip.start_file(format!("tabelas/{}", t.name), options).map_err(broken)?;
        let sql = format!("COPY {} ({}) TO STDOUT (FORMAT binary)", quoted(&t.name), column_list(t));
        let mut rows = tx.copy_out_raw(&sql).await.map_err(broken)?;
        while let Some(chunk) = rows.next().await {
            zip.write_all(&chunk.map_err(broken)?).map_err(broken)?;
        }
    }
    zip.finish().map_err(broken)?;
    Ok(())
}

/// Quem é referenciado entra primeiro, para as chaves estrangeiras baterem na volta.
fn insert_order(names: &[String], refs: &[(String, String)]) -> Vec<String> {
    let mut left: Vec<&String> = names.iter().collect();
    let mut done: HashSet<&str> = HashSet::new();
    let mut out = Vec::new();
    while !left.is_empty() {
        let ready = left.iter().position(|t| {
            refs.iter().all(|(child, parent)| {
                child != *t || parent == child || done.contains(parent.as_str()) || !names.contains(parent)
            })
        });
        // um ciclo (não existe hoje) segue na ordem que está; o banco recusa e nada muda
        let t = left.remove(ready.unwrap_or(0));
        done.insert(t.as_str());
        out.push(t.clone());
    }
    out
}

fn read_manifest<R: Read + Seek>(zip: &mut ZipArchive<R>) -> Result<Manifest, String> {
    let wrong = || "Este arquivo não é um backup do Novinho.".to_string();
    let file = zip.by_name(MANIFEST).map_err(|_| wrong())?;
    let m: Manifest = serde_json::from_reader(file.take(1 << 20)).map_err(|_| wrong())?;
    if m.format != FORMAT {
        return Err("Backup de um formato que este servidor não conhece.".into());
    }
    Ok(m)
}

/// Troca o conteúdo do banco pelo do backup. Tudo ou nada: qualquer erro desfaz.
async fn import_from(db: &PgPool, path: &Path) -> Result<(), String> {
    let mut zip = ZipArchive::new(File::open(path).map_err(broken)?).map_err(|_| "O arquivo não é um .zip válido.".to_string())?;
    let manifest = read_manifest(&mut zip)?;
    let mut tx = db.begin().await.map_err(broken)?;
    if manifest.schema > schema_version(&mut tx).await? {
        return Err("O backup é de um servidor mais novo. Atualize o servidor antes de importar.".into());
    }
    // só entram nomes que existem no banco: nada do arquivo vira comando
    let current: HashMap<String, HashSet<String>> =
        tables(&mut tx).await?.into_iter().map(|t| (t.name, t.columns.into_iter().collect())).collect();
    for t in &manifest.tables {
        let known = current.get(&t.name).is_some_and(|cols| t.columns.iter().all(|c| cols.contains(c)));
        if !known || t.columns.is_empty() {
            return Err(format!("O backup tem dados que este servidor não conhece (tabela {}).", t.name));
        }
    }
    let names: Vec<String> = manifest.tables.iter().map(|t| t.name.clone()).collect();
    if !names.iter().any(|n| n == "users") {
        return Err("O backup não tem as contas. Nada foi mudado.".into());
    }
    let refs: Vec<(String, String)> = sqlx::query_as(
        "SELECT c.relname::text, p.relname::text FROM pg_constraint k \
         JOIN pg_class c ON c.oid = k.conrelid JOIN pg_class p ON p.oid = k.confrelid \
         WHERE k.contype = 'f' AND c.relnamespace = 'public'::regnamespace",
    )
    .fetch_all(&mut *tx)
    .await
    .map_err(broken)?;
    let order = insert_order(&names, &refs);

    // os gatilhos (Lixeira, datas das fotos) ficam desligados enquanto os dados voltam como eram
    for n in current.keys() {
        sqlx::query(&format!("ALTER TABLE {} DISABLE TRIGGER USER", quoted(n))).execute(&mut *tx).await.map_err(broken)?;
    }
    let all = names.iter().map(|n| quoted(n)).collect::<Vec<_>>().join(", ");
    sqlx::query(&format!("TRUNCATE {all} CASCADE")).execute(&mut *tx).await.map_err(broken)?;
    for name in &order {
        let Some(t) = manifest.tables.iter().find(|t| &t.name == name) else { continue };
        let mut file = zip.by_name(&format!("tabelas/{name}")).map_err(|_| format!("Backup incompleto (falta {name})."))?;
        let sql = format!("COPY {} ({}) FROM STDIN (FORMAT binary)", quoted(name), column_list(t));
        let mut copy = tx.copy_in_raw(&sql).await.map_err(broken)?;
        let mut buf = vec![0u8; 256 * 1024];
        loop {
            match file.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    copy.send(&buf[..n]).await.map_err(broken)?;
                }
                Err(e) => {
                    let _ = copy.abort("arquivo corrompido").await;
                    return Err(format!("Backup corrompido: {e}"));
                }
            }
        }
        copy.finish().await.map_err(broken)?;
    }
    for (name, value) in &manifest.sequences {
        sqlx::query("SELECT setval(c.oid, $2) FROM pg_class c WHERE c.relkind = 'S' AND c.relnamespace = 'public'::regnamespace AND c.relname = $1")
            .bind(name)
            .bind(value)
            .execute(&mut *tx)
            .await
            .map_err(broken)?;
    }
    for n in current.keys() {
        sqlx::query(&format!("ALTER TABLE {} ENABLE TRIGGER USER", quoted(n))).execute(&mut *tx).await.map_err(broken)?;
    }
    tx.commit().await.map_err(broken)
}

/// Arquivo temporário que some sozinho.
struct Temp(PathBuf);

impl Temp {
    fn new(id: i64) -> Self {
        Temp(std::env::temp_dir().join(format!("novinho-backup-{id}.zip")))
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn failed(what: &str, e: String) -> AppError {
    AppError::Internal(format!("backup: {what}: {e}"))
}

async fn require_supreme(st: &AppState, user: i64) -> AppResult<()> {
    if user != supreme_id(st).await? {
        return Err(AppError::Forbidden);
    }
    Ok(())
}

async fn download(State(st): State<AppState>, Auth(u): Auth) -> AppResult<impl IntoResponse> {
    require_supreme(&st, u.id).await?;
    let temp = Temp::new(st.ids.next());
    export_to(&st.db, &temp.0).await.map_err(|e| failed("exportar", e))?;
    let file = File::open(&temp.0).map_err(|e| failed("abrir", broken(e)))?;
    let size = file.metadata().map_err(|e| failed("medir", broken(e)))?.len();
    audit::record(&st, Some(&u), "backup_export", "", "").await;
    // o temporário vai junto com a resposta e é apagado quando ela termina
    let chunks = futures_util::stream::unfold((file, temp), |(mut file, temp)| async move {
        let mut buf = vec![0u8; 256 * 1024];
        match file.read(&mut buf) {
            Ok(0) => None,
            Ok(n) => {
                buf.truncate(n);
                Some((Ok(buf), (file, temp)))
            }
            Err(e) => Some((Err(e), (file, temp))),
        }
    });
    Ok(([(header::CONTENT_TYPE, "application/zip".to_string()), (header::CONTENT_LENGTH, size.to_string())], Body::from_stream(chunks)))
}

async fn upload(State(st): State<AppState>, Auth(u): Auth, body: Body) -> AppResult<Response> {
    require_supreme(&st, u.id).await?;
    let temp = Temp::new(st.ids.next());
    let mut file = File::create(&temp.0).map_err(|e| failed("criar", broken(e)))?;
    let mut stream = body.into_data_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|_| AppError::BadRequest("o envio do arquivo foi interrompido"))?;
        file.write_all(&chunk).map_err(|e| failed("gravar", broken(e)))?;
    }
    drop(file);
    if let Err(e) = import_from(&st.db, &temp.0).await {
        eprintln!("backup: importar: {e}");
        return Ok((StatusCode::BAD_REQUEST, Json(novinho_proto::ErrorResp { error: e })).into_response());
    }
    audit::record(&st, None, "backup_import", &u.username, "").await;
    // o que estava na memória é do banco antigo: o Docker sobe o servidor de novo (restart: unless-stopped)
    tokio::spawn(async {
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        std::process::exit(0);
    });
    Ok(StatusCode::NO_CONTENT.into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn referenced_tables_come_first() {
        let names: Vec<String> = ["messages", "channels", "users"].iter().map(|s| s.to_string()).collect();
        let refs = vec![
            ("messages".to_string(), "channels".to_string()),
            ("messages".to_string(), "users".to_string()),
            ("messages".to_string(), "messages".to_string()),
            ("channels".to_string(), "users".to_string()),
        ];
        assert_eq!(insert_order(&names, &refs), ["users", "channels", "messages"]);
    }

    /// Ida e volta num Postgres de verdade. Roda com NOVINHO_TEST_DB=postgres://... (banco descartável).
    #[tokio::test]
    async fn backup_goes_and_comes_back() {
        let Ok(url) = std::env::var("NOVINHO_TEST_DB") else { return };
        let db = PgPool::connect(&url).await.unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        let run = |sql: &'static str| {
            let db = db.clone();
            async move { sqlx::query(sql).execute(&db).await.unwrap() }
        };
        run("TRUNCATE users, improvements, media CASCADE").await;
        run("INSERT INTO users (id, username, display_name, password_hash, created_at, avatar_img) VALUES (1,'ana','Ana','x',1,'\\x89504e470001')").await;
        run("INSERT INTO improvements (id, body, kind, author, created_at, updated_at) VALUES (5,'olá','bug','Ana',1,1)").await;
        run("INSERT INTO improvement_files (id, improvement_id, name, mime, data, created_at) VALUES (6,5,'p','image/png','\\x00ff00',1)").await;

        // conversa direta com foto e anexo, um apagado para a Lixeira, bloqueio e fixado
        run("INSERT INTO users (id, username, display_name, password_hash, created_at) VALUES (3,'leo','Léo','x',1)").await;
        run("INSERT INTO guilds (id, name, owner_id, created_at) VALUES (1,'g',1,1)").await;
        run("INSERT INTO channels (id, guild_id, name, kind, created_at) VALUES (10,1,'dm-10','text',1)").await;
        run("INSERT INTO dm_threads (channel_id, user_a, user_b, opened_by) VALUES (10,1,3,1)").await;
        run("INSERT INTO messages (id, channel_id, author_id, content, created_at, attach_image) VALUES (11,10,1,'segredo',1,TRUE)").await;
        run("INSERT INTO media (id, kind, name, mime, data, message_id, channel_id, created_at) VALUES (12,'chat','f.png','image/png','\\x01',11,10,1)").await;
        run("INSERT INTO media (id, kind, name, mime, data, message_id, channel_id, created_at, trashed_at) VALUES (13,'chat','a.zip','x','\\x02',11,10,1,2)").await;
        run("INSERT INTO dm_blocks (blocker, blocked) VALUES (3,1)").await;
        run("INSERT INTO dm_pins (user_id, other_id) VALUES (1,3)").await;

        let temp = Temp::new(now_ms());
        export_to(&db, &temp.0).await.unwrap();
        // apagar a conta leva as DMs dela de vez
        run("DELETE FROM users WHERE id = 3").await;
        let left: (i64, i64, i64) = sqlx::query_as("SELECT (SELECT count(*) FROM messages), (SELECT count(*) FROM media WHERE kind = 'chat'), (SELECT count(*) FROM dm_threads)")
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(left, (0, 0, 0));
        run("DELETE FROM improvements").await;
        run("UPDATE users SET display_name = 'Outra'").await;
        run("INSERT INTO users (id, username, display_name, password_hash, created_at) VALUES (2,'bia','Bia','x',1)").await;
        import_from(&db, &temp.0).await.unwrap();

        let users: Vec<(i64, String, Vec<u8>)> = sqlx::query_as("SELECT id, display_name, avatar_img FROM users WHERE id = 1").fetch_all(&db).await.unwrap();
        assert_eq!(users, vec![(1, "Ana".to_string(), vec![0x89, 0x50, 0x4e, 0x47, 0, 1])]);
        let (data,): (Vec<u8>,) = sqlx::query_as("SELECT data FROM improvement_files WHERE id = 6").fetch_one(&db).await.unwrap();
        assert_eq!(data, vec![0, 255, 0]);
        // as DMs voltam inteiras
        let (text,): (String,) = sqlx::query_as("SELECT content FROM messages WHERE channel_id = 10").fetch_one(&db).await.unwrap();
        assert_eq!(text, "segredo");
        let files: Vec<(i64, Vec<u8>, bool)> = sqlx::query_as("SELECT id, data, trashed_at IS NOT NULL FROM media ORDER BY id").fetch_all(&db).await.unwrap();
        // (o que foi para a Lixeira depois do backup não fica)
        assert_eq!(files, vec![(12, vec![1], false), (13, vec![2], true)]);
        let rest: (i64, i64, i64) = sqlx::query_as("SELECT (SELECT count(*) FROM dm_threads), (SELECT count(*) FROM dm_blocks), (SELECT count(*) FROM dm_pins)")
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(rest, (1, 1, 1));
    }
}
