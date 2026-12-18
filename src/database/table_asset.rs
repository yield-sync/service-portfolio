use sqlx::MySqlPool;

use crate::util::cik::cik_variants;


pub async fn exists(db: &MySqlPool, asset_id: i32) -> Result<bool, sqlx::Error>
{
	let row: Option<(i32,)> = sqlx::query_as("SELECT id FROM asset WHERE id = ?").bind(asset_id).fetch_optional(
		db
	).await?;

	Ok(row.is_some())
}

/**
* Find a security's asset id by (normalized) CIK, matching the padded and unpadded stored forms
*/
pub async fn asset_id_by_cik(db: &MySqlPool, normalized_cik: &str) -> Result<Option<i32>, sqlx::Error>
{
	let (unpadded, padded) = cik_variants(normalized_cik);

	let row: Option<(i32,)> = sqlx::query_as("SELECT asset_id FROM security WHERE cik IN (?, ?) LIMIT 1").bind(
		unpadded
	).bind(
		padded
	).fetch_optional(
		db
	).await?;

	Ok(row.map(|r| r.0))
}

pub async fn asset_id_by_coingecko_id(db: &MySqlPool, coingecko_id: &str) -> Result<Option<i32>, sqlx::Error>
{
	let row: Option<(i32,)> = sqlx::query_as("SELECT asset_id FROM cryptocurrency WHERE coingecko_id = ?").bind(
		coingecko_id
	).fetch_optional(
		db
	).await?;

	Ok(row.map(|r| r.0))
}
