use rust_decimal::Decimal;
use serde::Serialize;
use sqlx::{ FromRow, MySqlPool };


/**
* Target allocation per industry of a sector for a portfolio (table portfolio_allocation_industry)
*/
#[derive(Debug, FromRow, Serialize)]
pub struct IndustryAllocationRow
{
	pub sector: String,
	pub industry: String,
	pub percent_allocation: Decimal,
}


pub async fn select_by_portfolio(db: &MySqlPool, portfolio_id: i32) -> Result<Vec<IndustryAllocationRow>, sqlx::Error>
{
	sqlx::query_as::<_, IndustryAllocationRow>(
		r#"
			SELECT sector, industry, percent_allocation
			FROM portfolio_allocation_industry
			WHERE portfolio_id = ?
			ORDER BY sector, industry
		"#
	).bind(
		portfolio_id
	).fetch_all(
		db
	).await
}

/**
* Sum of the portfolio's industry targets in `sector`, excluding `industry` itself
*/
pub async fn total_for_sector_excluding(
	db: &MySqlPool,
	portfolio_id: i32,
	sector: &str,
	industry: &str,
) -> Result<Decimal, sqlx::Error>
{
	let row: (Option<Decimal>,) = sqlx::query_as(
		r#"
			SELECT SUM(percent_allocation)
			FROM portfolio_allocation_industry
			WHERE portfolio_id = ? AND sector = ? AND industry <> ?
		"#
	).bind(
		portfolio_id
	).bind(
		sector
	).bind(
		industry
	).fetch_one(
		db
	).await?;

	Ok(row.0.unwrap_or_default())
}

pub async fn upsert(
	db: &MySqlPool,
	portfolio_id: i32,
	sector: &str,
	industry: &str,
	percent_allocation: Decimal,
) -> Result<(), sqlx::Error>
{
	sqlx::query(
		r#"
			INSERT INTO portfolio_allocation_industry (portfolio_id, sector, industry, percent_allocation)
			VALUES (?, ?, ?, ?)
			ON DUPLICATE KEY UPDATE percent_allocation = VALUES(percent_allocation)
		"#
	).bind(
		portfolio_id
	).bind(
		sector
	).bind(
		industry
	).bind(
		percent_allocation
	).execute(
		db
	).await?;

	Ok(())
}

pub async fn delete(db: &MySqlPool, portfolio_id: i32, sector: &str, industry: &str) -> Result<bool, sqlx::Error>
{
	let result = sqlx::query(
		"DELETE FROM portfolio_allocation_industry WHERE portfolio_id = ? AND sector = ? AND industry = ?"
	).bind(
		portfolio_id
	).bind(
		sector
	).bind(
		industry
	).execute(
		db
	).await?;

	Ok(result.rows_affected() > 0)
}
