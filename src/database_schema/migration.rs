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
* service-asset merged the crypto sectors into "DeFi": move targets (adding them up) and overrides over. One statement
* string in a transaction, so a failed run can't add the targets twice.
*/
static M0003_MERGE_CRYPTO_SECTORS_INTO_DEFI: &[&str] = &[
	r#"
		START TRANSACTION;

		INSERT INTO portfolio_allocation_sector (portfolio_id, sector, percent_allocation)
		SELECT merged.portfolio_id, 'DeFi', merged.total
		FROM (
			SELECT portfolio_id, LEAST(SUM(percent_allocation), 100) AS total
			FROM portfolio_allocation_sector
			WHERE sector IN (
				'Decentralized Exchange',
				'Decentralized Exchange Derivatives',
				'Decentralized Infrastructure',
				'Decentralized Insurance',
				'Decentralized Lending',
				'Decentralized Macro',
				'Layer Bridge',
				'Layer 1',
				'Layer 2',
				'Liquid Staked Derivatives',
				'Oracle',
				'Synthetic Assets'
			)
			GROUP BY portfolio_id
		) AS merged
		ON DUPLICATE KEY UPDATE
			percent_allocation = LEAST(portfolio_allocation_sector.percent_allocation + merged.total, 100);

		DELETE FROM portfolio_allocation_sector
		WHERE sector IN (
			'Decentralized Exchange',
			'Decentralized Exchange Derivatives',
			'Decentralized Infrastructure',
			'Decentralized Insurance',
			'Decentralized Lending',
			'Decentralized Macro',
			'Layer Bridge',
			'Layer 1',
			'Layer 2',
			'Liquid Staked Derivatives',
			'Oracle',
			'Synthetic Assets'
		);

		UPDATE `position`
		SET sector_override = 'DeFi'
		WHERE sector_override IN (
			'Decentralized Exchange',
			'Decentralized Exchange Derivatives',
			'Decentralized Infrastructure',
			'Decentralized Insurance',
			'Decentralized Lending',
			'Decentralized Macro',
			'Layer Bridge',
			'Layer 1',
			'Layer 2',
			'Liquid Staked Derivatives',
			'Oracle',
			'Synthetic Assets'
		);

		COMMIT;
	"#,
];

static M0004_INDUSTRY_TARGETS: &[&str] = &[
	r#"
		CREATE TABLE IF NOT EXISTS portfolio_allocation_industry (
			portfolio_id INT NOT NULL,
			FOREIGN KEY (portfolio_id) REFERENCES portfolio(id) ON DELETE CASCADE,

			industry VARCHAR(255) NOT NULL,
			FOREIGN KEY (industry) REFERENCES industry(industry) ON DELETE CASCADE,

			percent_allocation DECIMAL(5,2) NOT NULL DEFAULT 0.00 CHECK (
				percent_allocation BETWEEN 0.00 AND 100.00
			),

			-- Constraints
			UNIQUE KEY unique_portfolio_industry (portfolio_id, industry)
		);
	"#,
];

static M0005_INDUSTRY_OVERRIDE: &[&str] = &[
	r#"
		ALTER TABLE `position`
			ADD COLUMN industry_override VARCHAR(255) DEFAULT NULL,
			ADD CONSTRAINT position_industry_override FOREIGN KEY (industry_override) REFERENCES industry(industry)
				ON DELETE SET NULL
		;
	"#,
];

/**
* Industries no longer belong to a sector, so an industry target is saved with the sector it applies to
*/
static M0006_INDUSTRY_TARGET_SECTOR: &[&str] = &[
	r#"
		ALTER TABLE portfolio_allocation_industry
			ADD COLUMN sector VARCHAR(255) NOT NULL DEFAULT 'Other',
			ADD CONSTRAINT industry_target_sector FOREIGN KEY (sector) REFERENCES sector(sector) ON DELETE CASCADE,
			DROP INDEX unique_portfolio_industry,
			ADD UNIQUE KEY unique_portfolio_sector_industry (portfolio_id, sector, industry)
		;
	"#,
];

/**
* Files existing targets and industry overrides under the sector the industry belonged to, so they mean what they did.
* Only runs where industry.sector still exists (service-asset drops it).
*/
static M0007_KEEP_INDUSTRY_SECTORS: &[&str] = &[
	r#"
		UPDATE portfolio_allocation_industry a
		INNER JOIN industry i ON i.industry = a.industry
		SET a.sector = i.sector;
	"#,
	r#"
		UPDATE `position` p
		INNER JOIN industry i ON i.industry = p.industry_override
		SET p.sector_override = i.sector;
	"#,
];

/**
* A sector's industry targets can't total more than 100. The insert trigger also runs for an upsert of an existing row,
* so both leave the row's own industry out of the sum.
*/
static M0008_INDUSTRY_TARGET_LIMIT: &[&str] = &[
	r#"
		CREATE TRIGGER IF NOT EXISTS before_insert_industry_target
		BEFORE INSERT ON portfolio_allocation_industry
		FOR EACH ROW
		BEGIN
			DECLARE locked_portfolio INT;
			DECLARE total_allocation DECIMAL(9,2);

			-- Two writes at once must not both pass the check
			SELECT id INTO locked_portfolio FROM portfolio WHERE id = NEW.portfolio_id FOR UPDATE;

			SELECT COALESCE(SUM(percent_allocation), 0)
			INTO total_allocation
			FROM portfolio_allocation_industry
			WHERE portfolio_id = NEW.portfolio_id
			  AND sector = NEW.sector
			  AND industry != NEW.industry;

			IF total_allocation + NEW.percent_allocation > 100 THEN
				SIGNAL SQLSTATE '45000'
				SET MESSAGE_TEXT = '[before insert] Industry targets for the sector exceed 100';
			END IF;
		END;
	"#,
	r#"
		CREATE TRIGGER IF NOT EXISTS before_update_industry_target
		BEFORE UPDATE ON portfolio_allocation_industry
		FOR EACH ROW
		BEGIN
			DECLARE locked_portfolio INT;
			DECLARE total_allocation DECIMAL(9,2);

			-- Two writes at once must not both pass the check
			SELECT id INTO locked_portfolio FROM portfolio WHERE id = NEW.portfolio_id FOR UPDATE;

			SELECT COALESCE(SUM(percent_allocation), 0)
			INTO total_allocation
			FROM portfolio_allocation_industry
			WHERE portfolio_id = NEW.portfolio_id
			  AND sector = NEW.sector
			  AND industry != OLD.industry;

			IF total_allocation + NEW.percent_allocation > 100 THEN
				SIGNAL SQLSTATE '45000'
				SET MESSAGE_TEXT = '[before update] Industry targets for the sector exceed 100';
			END IF;
		END;
	"#,
];

/**
* Lets service-asset rename an industry: targets and overrides follow it
*/
static M0009_INDUSTRY_RENAMES_FOLLOW: &[&str] = &[
	r#"
		ALTER TABLE portfolio_allocation_industry
			DROP FOREIGN KEY portfolio_allocation_industry_ibfk_2,
			ADD CONSTRAINT industry_target_industry FOREIGN KEY (industry) REFERENCES industry(industry)
				ON DELETE CASCADE ON UPDATE CASCADE
		;
	"#,
	r#"
		ALTER TABLE `position`
			DROP FOREIGN KEY position_industry_override,
			ADD CONSTRAINT position_industry_override_follows_renames FOREIGN KEY (industry_override)
				REFERENCES industry(industry) ON DELETE SET NULL ON UPDATE CASCADE
		;
	"#,
];

/**
* Numbered migrations for the tables this service owns. Each runs once and is recorded in
* service_portfolio_schema_migration. Never edit one that has been deployed; add a new one instead.
*/
pub static MIGRATIONS: &[(&str, &[&str])] = &[
	("0001_initial_tables", M0001_INITIAL_TABLES),
	("0002_watchlists", M0002_WATCHLISTS),
	("0003_merge_crypto_sectors_into_defi", M0003_MERGE_CRYPTO_SECTORS_INTO_DEFI),
	("0004_industry_targets", M0004_INDUSTRY_TARGETS),
	("0005_industry_override", M0005_INDUSTRY_OVERRIDE),
	("0006_industry_target_sector", M0006_INDUSTRY_TARGET_SECTOR),
	("0007_keep_industry_sectors", M0007_KEEP_INDUSTRY_SECTORS),
	("0008_industry_target_limit", M0008_INDUSTRY_TARGET_LIMIT),
	("0009_industry_renames_follow", M0009_INDUSTRY_RENAMES_FOLLOW),
];
