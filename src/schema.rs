use sqlx::MySqlPool;


/// Tables other services own that this service's tables and views point at
const REQUIRED_TABLES: [&str; 6] = [
	"asset",
	"cryptocurrency",
	"sector",
	"security",
	"security_exchange_ticker",
	"user",
];

static M0001_INITIAL_TABLES: &[&str] = &[
	r#"
		CREATE TABLE IF NOT EXISTS portfolio (
			user_id INT NOT NULL,
			FOREIGN KEY (user_id) REFERENCES user(id) ON DELETE CASCADE,

			id INT AUTO_INCREMENT PRIMARY KEY,

			name VARCHAR(255) NOT NULL,

			created DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP
		);
	"#,
	r#"
		CREATE TABLE IF NOT EXISTS portfolio_allocation_sector (
			portfolio_id INT NOT NULL,
			FOREIGN KEY (portfolio_id) REFERENCES portfolio(id) ON DELETE CASCADE,

			sector VARCHAR(255) NOT NULL,
			FOREIGN KEY (sector) REFERENCES sector(sector) ON DELETE CASCADE,

			percent_allocation DECIMAL(5,2) NOT NULL DEFAULT 0.00 CHECK (
				percent_allocation BETWEEN 0.00 AND 100.00
			),

			-- Constraints
			UNIQUE KEY unique_portfolio_sector (portfolio_id, sector)
		);
	"#,
	r#"
		CREATE TABLE IF NOT EXISTS `position` (
			asset_id INT NOT NULL,
			FOREIGN KEY (asset_id) REFERENCES asset(id) ON DELETE CASCADE,

			portfolio_id INT NOT NULL,
			FOREIGN KEY (portfolio_id) REFERENCES portfolio(id) ON DELETE CASCADE,

			sector_override VARCHAR(255) DEFAULT NULL,
			FOREIGN KEY (sector_override) REFERENCES sector(sector) ON DELETE CASCADE,

			id INT AUTO_INCREMENT PRIMARY KEY,

			percent_allocation DECIMAL(5,2) NOT NULL DEFAULT 0.00 CHECK (
				percent_allocation BETWEEN 0.00 AND 100.00
			),
			balance DECIMAL(20,8) NOT NULL DEFAULT 0 CHECK (balance >= 0),
			created DATETIME DEFAULT CURRENT_TIMESTAMP,

			-- Indexes
			INDEX idx_position_portfolio_id (portfolio_id),
			INDEX idx_position_asset_id (asset_id),
			INDEX idx_position_sector_override (sector_override),

			-- Constraints
			UNIQUE (portfolio_id, asset_id)
		);
	"#,
	r#"
		CREATE TRIGGER IF NOT EXISTS before_insert_position
		BEFORE INSERT ON `position`
		FOR EACH ROW
		BEGIN
			DECLARE total_allocation DECIMAL(5,2);
			SELECT COALESCE(SUM(percent_allocation), 0)
			INTO total_allocation
			FROM `position`
			WHERE portfolio_id = NEW.portfolio_id;

			IF total_allocation + NEW.percent_allocation > 100 THEN
				SIGNAL SQLSTATE '45000'
				SET MESSAGE_TEXT = '[before insert] Total percent allocation for the portfolio exceeds 100';
			END IF;
		END;
	"#,
	r#"
		CREATE TRIGGER IF NOT EXISTS before_update_position
		BEFORE UPDATE ON `position`
		FOR EACH ROW
		BEGIN
			DECLARE total_allocation DECIMAL(5,2);

			SELECT COALESCE(SUM(percent_allocation), 0)
			INTO total_allocation
			FROM `position`
			WHERE portfolio_id = NEW.portfolio_id
			  AND id != OLD.id;

			IF total_allocation + NEW.percent_allocation > 100 THEN
				SIGNAL SQLSTATE '45000'
				SET MESSAGE_TEXT = '[before update] Total percent allocation for the portfolio exceeds 100';
			END IF;
		END;
	"#,
];

/**
* Numbered migrations for the tables this service owns. Each runs once and is recorded in
* service_portfolio_schema_migration. Never edit one that has been deployed; add a new one instead.
*/
pub static MIGRATIONS: &[(&str, &[&str])] = &[
	("0001_initial_tables", M0001_INITIAL_TABLES),
];

/**
* Views, dropped and created again on every start so edits here always reach the database.
*/
pub static RECREATED: &[&str] = &[
	/*
	* Position (a portfolio position with its asset, security or cryptocurrency, and one primary ticker)
	*
	* @dev A security can have several tickers (BRK-A, BRK-B). The primary ticker is the first by ticker then exchange,
	* so each position is one row. ROW_NUMBER instead of LATERAL so it also runs on MariaDB.
	* Filter with WHERE portfolio_id = ? and ORDER BY percent_allocation DESC, id.
	*/
	r#"DROP VIEW IF EXISTS v_position_detail;"#,
	r#"
		CREATE VIEW v_position_detail AS
			SELECT
				p.id,
				p.portfolio_id,
				p.asset_id,
				p.balance,
				p.percent_allocation,
				p.sector_override,
				p.created,

				a.type AS asset_type,
				a.name,
				a.sector,
				a.industry,
				COALESCE(p.sector_override, a.sector) AS effective_sector,

				s.cik,
				s.price_on_refresh AS price,
				primary_ticker.exchange,

				c.coingecko_id,

				COALESCE(primary_ticker.ticker, c.symbol) AS symbol
			FROM `position` p
			JOIN asset a ON a.id = p.asset_id
			LEFT JOIN security s ON s.asset_id = a.id
			LEFT JOIN cryptocurrency c ON c.asset_id = a.id
			LEFT JOIN (
				SELECT
					sxt.security_cik,
					sxt.ticker,
					sxt.exchange,
					ROW_NUMBER() OVER (PARTITION BY sxt.security_cik ORDER BY sxt.ticker, sxt.exchange) AS rn
				FROM security_exchange_ticker sxt
			) primary_ticker ON primary_ticker.security_cik = s.cik AND primary_ticker.rn = 1
		;
	"#,
];

/**
* Creates this service's tables and triggers (migrations run once each), then recreates its views.
*/
pub async fn prepare(db: &MySqlPool) -> Result<(), Box<dyn std::error::Error>>
{
	let found: Vec<(String,)> = sqlx::query_as(
		"SELECT table_name FROM information_schema.tables WHERE table_schema = DATABASE()"
	).fetch_all(
		db
	).await?;

	let missing: Vec<&str> = REQUIRED_TABLES.iter().copied().filter(
		|required| !found.iter().any(|(table,)| table == required)
	).collect();

	if !missing.is_empty()
	{
		return Err(format!("Missing tables {:?}. Start the services that own them first.", missing).into());
	}

	sqlx::query(
		r#"
			CREATE TABLE IF NOT EXISTS service_portfolio_schema_migration (
				name VARCHAR(255) NOT NULL PRIMARY KEY,
				applied_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP
			)
		"#
	).execute(
		db
	).await?;

	let applied: Vec<(String,)> = sqlx::query_as("SELECT name FROM service_portfolio_schema_migration").fetch_all(
		db
	).await?;

	for (name, statements) in MIGRATIONS
	{
		if applied.iter().any(|(applied_name,)| applied_name == name)
		{
			continue;
		}

		println!("Applying migration {}..", name);

		// raw_sql: MySQL can't run CREATE TRIGGER as a prepared statement
		for statement in statements.iter()
		{
			sqlx::raw_sql(statement).execute(db).await.map_err(|e| format!("Migration {} failed: {}", name, e))?;
		}

		sqlx::query("INSERT INTO service_portfolio_schema_migration (name) VALUES (?)").bind(name).execute(db).await?;
	}

	for statement in RECREATED
	{
		sqlx::raw_sql(statement).execute(db).await?;
	}

	Ok(())
}


/**
* DB tests need APP__DATABASE__URL pointing at a scratch database where the other services have already set up their
* tables. Run with: cargo test -- --ignored --test-threads=1
*/
#[cfg(test)]
mod tests
{
	use std::env;

	use dotenvy::dotenv;

	use super::*;


	async fn test_db() -> MySqlPool
	{
		dotenv().ok();

		let db: MySqlPool = MySqlPool::connect(&env::var("APP__DATABASE__URL").unwrap()).await.unwrap();

		prepare(&db).await.unwrap();

		db
	}

	/**
	* A user, a portfolio and two security assets to hang test positions on. Returns (portfolio id, asset ids).
	*/
	async fn create_test_portfolio(db: &MySqlPool) -> (u64, u64, u64)
	{
		sqlx::query("DELETE FROM user WHERE email = 'service-portfolio-test@example.com'").execute(db).await.unwrap();
		sqlx::query("DELETE FROM asset WHERE name LIKE 'Portfolio Service Test Corp%'").execute(db).await.unwrap();

		let user_id: u64 = sqlx::query(
			"INSERT INTO user (email, password) VALUES ('service-portfolio-test@example.com', 'x')"
		).execute(
			db
		).await.unwrap().last_insert_id();

		let portfolio_id: u64 = sqlx::query("INSERT INTO portfolio (user_id, name) VALUES (?, 'Test')").bind(
			user_id
		).execute(
			db
		).await.unwrap().last_insert_id();

		let first_asset_id: u64 = sqlx::query(
			r#"
				INSERT INTO asset (name, type, sector, industry)
				VALUES ('Portfolio Service Test Corp A', 'security', 'Technology', 'Other')
			"#
		).execute(
			db
		).await.unwrap().last_insert_id();

		let second_asset_id: u64 = sqlx::query(
			r#"
				INSERT INTO asset (name, type, sector, industry)
				VALUES ('Portfolio Service Test Corp B', 'security', 'Technology', 'Other')
			"#
		).execute(
			db
		).await.unwrap().last_insert_id();

		(portfolio_id, first_asset_id, second_asset_id)
	}

	async fn delete_test_portfolio(db: &MySqlPool)
	{
		sqlx::query("DELETE FROM user WHERE email = 'service-portfolio-test@example.com'").execute(db).await.unwrap();
		sqlx::query("DELETE FROM asset WHERE name LIKE 'Portfolio Service Test Corp%'").execute(db).await.unwrap();
	}

	#[tokio::test]
	#[ignore]
	async fn prepare_is_safe_to_run_twice()
	{
		let db: MySqlPool = test_db().await;

		prepare(&db).await.unwrap();

		let (count,): (i64,) = sqlx::query_as(
			"SELECT COUNT(*) FROM service_portfolio_schema_migration WHERE name = '0001_initial_tables'"
		).fetch_one(
			&db
		).await.unwrap();

		assert_eq!(count, 1);
	}

	#[tokio::test]
	#[ignore]
	async fn position_allocation_over_100_is_rejected()
	{
		let db: MySqlPool = test_db().await;
		let (portfolio_id, first_asset_id, second_asset_id) = create_test_portfolio(&db).await;

		sqlx::query("INSERT INTO `position` (asset_id, portfolio_id, percent_allocation) VALUES (?, ?, 80)").bind(
			first_asset_id
		).bind(
			portfolio_id
		).execute(
			&db
		).await.unwrap();

		let insert_over: Result<_, sqlx::Error> = sqlx::query(
			"INSERT INTO `position` (asset_id, portfolio_id, percent_allocation) VALUES (?, ?, 30)"
		).bind(
			second_asset_id
		).bind(
			portfolio_id
		).execute(
			&db
		).await;

		assert!(insert_over.is_err(), "insert taking the portfolio past 100% must be rejected");

		sqlx::query("INSERT INTO `position` (asset_id, portfolio_id, percent_allocation) VALUES (?, ?, 20)").bind(
			second_asset_id
		).bind(
			portfolio_id
		).execute(
			&db
		).await.unwrap();

		let update_over: Result<_, sqlx::Error> = sqlx::query(
			"UPDATE `position` SET percent_allocation = 30 WHERE portfolio_id = ? AND asset_id = ?"
		).bind(
			portfolio_id
		).bind(
			second_asset_id
		).execute(
			&db
		).await;

		assert!(update_over.is_err(), "update taking the portfolio past 100% must be rejected");

		let (count, name): (i64, String) = sqlx::query_as(
			"SELECT COUNT(*), MIN(name) FROM v_position_detail WHERE portfolio_id = ?"
		).bind(
			portfolio_id
		).fetch_one(
			&db
		).await.unwrap();

		assert_eq!(count, 2);
		assert_eq!(name, "Portfolio Service Test Corp A");

		delete_test_portfolio(&db).await;
	}
}
