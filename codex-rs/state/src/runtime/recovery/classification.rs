use sqlx::error::DatabaseError;

pub fn is_sqlite_corruption_error(err: &anyhow::Error) -> bool {
    err.chain().any(sqlite_error_source_is_corruption)
}

fn sqlite_error_source_is_corruption(source: &(dyn std::error::Error + 'static)) -> bool {
    if let Some(err) = source.downcast_ref::<libsqlite3_sys::Error>() {
        return matches!(
            err.code,
            libsqlite3_sys::ErrorCode::DatabaseCorrupt | libsqlite3_sys::ErrorCode::NotADatabase
        );
    }

    let sqlite_error = source
        .downcast_ref::<sqlx::sqlite::SqliteError>()
        .or_else(|| {
            source
                .downcast_ref::<sqlx::Error>()?
                .as_database_error()?
                .try_downcast_ref::<sqlx::sqlite::SqliteError>()
        });
    let Some(err) = sqlite_error else {
        return false;
    };

    // SQLx exposes SQLite's extended result code as a decimal string.
    err.code()
        .and_then(|code| code.parse::<i32>().ok())
        .is_some_and(|code| {
            matches!(
                libsqlite3_sys::Error::new(code).code,
                libsqlite3_sys::ErrorCode::DatabaseCorrupt
                    | libsqlite3_sys::ErrorCode::NotADatabase
            )
        })
}

pub fn sqlite_error_detail_is_lock(detail: &str) -> bool {
    let detail = detail.to_ascii_lowercase();
    detail.contains("database is locked") || detail.contains("database is busy")
}
