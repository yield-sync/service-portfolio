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

static M0002_WATCHLISTS: &[&str] = &[
	r#"
		CREATE TABLE IF NOT EXISTS watchlist (
			user_id INT NOT NULL,
			FOREIGN KEY (user_id) REFERENCES user(id) ON DELETE CASCADE,

			id INT AUTO_INCREMENT PRIMARY KEY,

			name VARCHAR(255) NOT NULL,

			created DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP
		);
	"#,
	r#"
		CREATE TABLE IF NOT EXISTS watchlist_asset (
			watchlist_id INT NOT NULL,
			FOREIGN KEY (watchlist_id) REFERENCES watchlist(id) ON DELETE CASCADE,

			asset_id INT NOT NULL,
			FOREIGN KEY (asset_id) REFERENCES asset(id) ON DELETE CASCADE,

			created DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,

			PRIMARY KEY (watchlist_id, asset_id)
		);
	"#,
];

/**
* Numbered migrations for the tables this service owns. Each runs once and is recorded in
* service_portfolio_schema_migration. Never edit one that has been deployed; add a new one instead.
*/
pub static MIGRATIONS: &[(&str, &[&str])] = &[
	("0001_initial_tables", M0001_INITIAL_TABLES),
	("0002_watchlists", M0002_WATCHLISTS),
];
