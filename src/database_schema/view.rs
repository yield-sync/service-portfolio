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
