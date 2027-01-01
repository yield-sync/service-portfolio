use rust_decimal::Decimal;
use serde::Serialize;
use sqlx::{ FromRow, MySqlPool };


/**
* Target allocation per industry for a portfolio (table portfolio_allocation_industry)
*/
#[derive(Debug, FromRow, Serialize)]
pub struct IndustryAllocationRow
{
	pub industry: String,
	pub percent_allocation: Decimal,
}


pub async fn select_by_portfolio(db: &MySqlPool, portfolio_id: i32) -> Result<Vec<IndustryAllocationRow>, sqlx::Error>
{
	sqlx::query_as::<_, IndustryAllocationRow>(
		"SELECT industry, percent_allocation FROM portfolio_allocation_industry WHERE portfolio_id = ? ORDER BY industry"
	).bind(
		portfolio_id
	).fetch_all(
		db
	).await
}

/**
* Sum of targets for the portfolio, excluding one industry (the one being set)
*/
pub async fn total_excluding(db: &MySqlPool, portfolio_id: i32, industry: &str) -> Result<Decimal, sqlx::Error>
{
	let row: (Option<Decimal>,) = sqlx::query_as(
		"SELECT SUM(percent_allocation) FROM portfolio_allocation_industry WHERE portfolio_id = ? AND industry <> ?"
	).bind(
		portfolio_id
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
	industry: &str,
	percent_allocation: Decimal,
) -> Result<(), sqlx::Error>
{
	sqlx::query(
		r#"
			INSERT INTO portfolio_allocation_industry (portfolio_id, industry, percent_allocation)
			VALUES (?, ?, ?)
			ON DUPLICATE KEY UPDATE percent_allocation = VALUES(percent_allocation)
		"#
	).bind(
		portfolio_id
	).bind(
		industry
	).bind(
		percent_allocation
	).execute(
		db
	).await?;

	Ok(())
}

pub async fn delete(db: &MySqlPool, portfolio_id: i32, industry: &str) -> Result<bool, sqlx::Error>
{
	let result = sqlx::query("DELETE FROM portfolio_allocation_industry WHERE portfolio_id = ? AND industry = ?").bind(
		portfolio_id
	).bind(
		industry
	).execute(
		db
	).await?;

	Ok(result.rows_affected() > 0)
}
