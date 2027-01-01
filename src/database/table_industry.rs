use std::collections::HashMap;

use sqlx::MySqlPool;


pub async fn exists(db: &MySqlPool, industry: &str) -> Result<bool, sqlx::Error>
{
	let row: Option<(String,)> = sqlx::query_as("SELECT industry FROM industry WHERE industry = ?").bind(
		industry
	).fetch_optional(
		db
	).await?;

	Ok(row.is_some())
}

/**
* The sector each industry belongs to (industry name to sector)
*/
pub async fn sectors(db: &MySqlPool) -> Result<HashMap<String, String>, sqlx::Error>
{
	let rows: Vec<(String, String)> = sqlx::query_as("SELECT industry, sector FROM industry").fetch_all(db).await?;

	Ok(rows.into_iter().collect())
}
