use rust_decimal::Decimal;
use serde::Serialize;
use sqlx::{ FromRow, MySqlPool };


/**
* Target allocation per sector for a portfolio (table portfolio_allocation_sector)
*/
#[derive(Debug, FromRow, Serialize)]
pub struct SectorAllocationRow
{
	pub sector: String,
	pub percent_allocation: Decimal,
}


pub async fn select_by_portfolio(db: &MySqlPool, portfolio_id: i32) -> Result<Vec<SectorAllocationRow>, sqlx::Error>
{
	sqlx::query_as::<_, SectorAllocationRow>(
		"SELECT sector, percent_allocation FROM portfolio_allocation_sector WHERE portfolio_id = ? ORDER BY sector"
	).bind(
		portfolio_id
	).fetch_all(
		db
	).await
}

/**
* Sum of targets for the portfolio, excluding one sector (the one being set)
*/
pub async fn total_excluding(db: &MySqlPool, portfolio_id: i32, sector: &str) -> Result<Decimal, sqlx::Error>
{
	let row: (Option<Decimal>,) = sqlx::query_as(
		"SELECT SUM(percent_allocation) FROM portfolio_allocation_sector WHERE portfolio_id = ? AND sector <> ?"
	).bind(
		portfolio_id
	).bind(
		sector
	).fetch_one(
		db
	).await?;

	Ok(row.0.unwrap_or_default())
}

pub async fn upsert(
	db: &MySqlPool,
	portfolio_id: i32,
	sector: &str,
	percent_allocation: Decimal,
) -> Result<(), sqlx::Error>
{
	sqlx::query(
		r#"
			INSERT INTO portfolio_allocation_sector (portfolio_id, sector, percent_allocation)
			VALUES (?, ?, ?)
			ON DUPLICATE KEY UPDATE percent_allocation = VALUES(percent_allocation)
		"#
	).bind(
		portfolio_id
	).bind(
		sector
	).bind(
		percent_allocation
	).execute(
		db
	).await?;

	Ok(())
}

pub async fn delete(db: &MySqlPool, portfolio_id: i32, sector: &str) -> Result<bool, sqlx::Error>
{
	let result = sqlx::query("DELETE FROM portfolio_allocation_sector WHERE portfolio_id = ? AND sector = ?").bind(
		portfolio_id
	).bind(
		sector
	).execute(
		db
	).await?;

	Ok(result.rows_affected() > 0)
}
