use sqlx::MySqlPool;


pub async fn exists(db: &MySqlPool, sector: &str) -> Result<bool, sqlx::Error>
{
	let row: Option<(String,)> = sqlx::query_as("SELECT sector FROM sector WHERE sector = ?").bind(
		sector
	).fetch_optional(
		db
	).await?;

	Ok(row.is_some())
}
