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
