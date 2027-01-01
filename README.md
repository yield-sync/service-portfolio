# service-portfolio

Owns the portfolio tables in the shared `yield_sync_v1` database:

- `portfolio`, `portfolio_allocation_sector`, `portfolio_allocation_industry`, `position`
- `watchlist`, `watchlist_asset`
- the `before_insert_position` / `before_update_position` triggers (a portfolio's positions can't add up to more than
  100%)

It also handles every portfolio and watchlist route. Clients never call it directly: server checks the user's login,
then forwards `/api/portfolio/...` and `/api/watchlist/...` here unchanged, with the service key and the user's id.

## Who owns which tables

Every Yield Sync service shares one MySQL 8 database (`yield_sync_v1`). Each service creates and changes only its own
tables, listed here. It can read the others, but never changes them.

| Service | Owns |
|---|---|
| server | `user`, `user_recovery`, `user_verification` |
| service-asset | `asset`, `sector`, `industry` |
| service-security | `security`, `security_profile`, `security_exchange_ticker`, `security_estimated_earnings_and_revenue`, `filing`, the `filing_*` tables, `sec_filing_info`, `sec_submission_file_hash`, and the `v_asset_security`, `v_security_*` and `v_stock` views |
| service-cryptocurrency | `cryptocurrency`, `cryptocurrency_platform`, `query_cryptocurrency`, the `v_asset_cryptocurrency` view and the `create_cryptocurrency` procedure |
| service-portfolio | `portfolio`, `portfolio_allocation_sector`, `portfolio_allocation_industry`, `position` and its triggers, `watchlist`, `watchlist_asset` |
| service-candle | `asset_candle` and the `v_candle_*` views |

The code that actually creates each service's tables is its migrations file.

## How it shows a portfolio

`GET /portfolio/:id` reads the positions from its own `position` table, then fills in each one's details from the
services that own them:

1. service-asset `POST /asset/batch` with every position's asset id: name, type, sector, industry, and the CIK or
   CoinGecko id.
2. At the same time:
   - service-security `POST /security/batch` with the CIKs: main ticker, exchange and price.
   - service-cryptocurrency `POST /cryptocurrency/batch` with the CoinGecko ids: symbol.
3. It puts the answers together. `symbol` is the ticker for a security and the symbol for a cryptocurrency.

That's one call to each service however many positions there are, and none for a list that's empty (a portfolio
with no cryptocurrency never asks service-cryptocurrency). It never reads those services' tables. If any of them is
down or refuses the key, the read answers 503.

## Deploy order

Its tables point at tables other services own, and it asks the others when a portfolio is read, so deploy it after
them:

1. server (`user`)
2. service-asset (`asset`, `sector`, `POST /asset/batch`)
3. service-security (`POST /security/batch`)
4. service-cryptocurrency (`POST /cryptocurrency/batch`)
5. service-portfolio

If any of those tables are missing, it exits with an error that lists them.

## What it does on start

`database_schema::prepare` (`src/database_schema/mod.rs`):

1. Checks the tables above exist.
2. Runs its migrations (`src/database_schema/migration.rs`) that haven't run yet, recorded in
   `service_portfolio_schema_migration`. Every statement in `0001_initial_tables` is `IF NOT EXISTS`, so on a database
   that already has these tables it changes nothing.
3. Drops `v_position_detail` if an older version left it (`src/database_schema/view.rs`).

## API

### `GET /health`

Returns `ok`. Needs no key.

### Portfolio routes

Every other route needs both headers, which server sends:

- `Authorization: Bearer <APP__SERVICE_KEY>` (wrong or missing: 401)
- `X-User-Id: <user id>`, the user server logged in (missing: 400)

| Method | Path | Body | Returns |
|---|---|---|---|
| GET | `/portfolio` | | the user's portfolios |
| POST | `/portfolio` | `{ name }` | 201, the portfolio (max 5 per user) |
| GET | `/portfolio/:id` | | portfolio, positions, total allocation and sector totals (see How it shows a portfolio). Every `actual_percent` is by value (balance x price); holdings without a price are left out |
| PUT | `/portfolio/:id` | `{ name }` | the portfolio |
| DELETE | `/portfolio/:id` | | 204 |
| POST | `/portfolio/:id/position` | `{ asset_id \| cik \| coingecko_id, percent_allocation, balance, sector_override? }` | 201 `{ id, asset_id }` (max 150) |
| PUT | `/portfolio/:id/position/:position_id` | any of `{ percent_allocation, balance, sector_override, industry_override }` | 200. `null` clears an override. An industry override also decides the sector, so setting one override clears the other |
| DELETE | `/portfolio/:id/position/:position_id` | | 204 |
| GET | `/portfolio/:id/sector-allocation` | | `[{ sector, percent_allocation }]` |
| PUT | `/portfolio/:id/sector-allocation/:sector` | `{ percent_allocation }` | creates or updates the target; targets can't total more than 100 |
| DELETE | `/portfolio/:id/sector-allocation/:sector` | | 204 |
| PUT | `/portfolio/:id/industry-allocation/:industry` | `{ percent_allocation }` | optional target as a percent of the industry's sector; each sector's industry targets can't total more than 100 |
| DELETE | `/portfolio/:id/industry-allocation/:industry` | | 204 |

### Watchlist routes

Named lists of assets, with the same two headers. A user can have 10, each holding up to 100 assets.

| Method | Path | Body | Returns |
|---|---|---|---|
| GET | `/watchlist` | | the user's watchlists. Add `?cik=`, `?coingecko_id=` or `?asset_id=` for only those holding it |
| POST | `/watchlist` | `{ name }` | 201, the watchlist |
| GET | `/watchlist/:id` | | the watchlist and its assets, looked up the same way as a portfolio's. Assets with candles also get `price` and `changes` (percent per timeframe, from service-candle) |
| PUT | `/watchlist/:id` | `{ name }` | the watchlist |
| DELETE | `/watchlist/:id` | | 204 |
| POST | `/watchlist/:id/asset` | `{ asset_id \| cik \| coingecko_id }` | 201 `{ asset_id }` |
| DELETE | `/watchlist/:id/asset/:asset_id` | | 204 |

Adding a position asks service-asset for the asset id (`GET /asset/:id`, `/asset/security/:cik` or
`/asset/cryptocurrency/:coingecko_id`); if service-asset is down it answers 503. Another user's portfolio answers 404,
so its id isn't revealed. Errors are `{ "error": "<message>" }`.

## Configuration

See `.env.example`.

| Variable | Required | |
|---|---|---|
| `APP__DATABASE__URL` | yes | e.g. `mysql://user:password@host:3306/yield_sync_v1` |
| `APP__SERVICE_ASSET__URL` | yes | service-asset, e.g. `http://service-asset.railway.internal:8080` |
| `APP__SERVICE_ASSET__KEY` | yes | service-asset's `APP__SERVICE_KEY` |
| `APP__SERVICE_SECURITY__URL` | yes | service-security, e.g. `http://service-security.railway.internal:8080` |
| `APP__SERVICE_SECURITY__KEY` | yes | service-security's `APP__SERVICE_KEY` |
| `APP__SERVICE_CRYPTOCURRENCY__URL` | yes | service-cryptocurrency, e.g. `http://service-cryptocurrency.railway.internal:8080` |
| `APP__SERVICE_CRYPTOCURRENCY__KEY` | yes | service-cryptocurrency's `APP__SERVICE_KEY` |
| `APP__SERVICE_CANDLE__URL` | no | service-candle, for stock prices (portfolios and watchlists) and watchlist gains |
| `APP__SERVICE_CANDLE__KEY` | no | service-candle's `APP__SERVICE_KEY` |
| `APP__SERVICE_KEY` | yes | Shared secret. server's `APP__SERVICE_PORTFOLIO__KEY` must be the same value |
| `PORT` | no | Defaults to `8080` |

On start it creates the database in the URL (e.g. `yield_sync_v1`) if it doesn't exist yet, so the MySQL user needs
`CREATE` permission on it.

## Tests

```sh
cargo test
```

runs the service key checks, which need no database. The database tests are ignored by default. Point
`APP__DATABASE__URL` at a scratch database where the other services have already set up their tables, then run:

```sh
cargo test -- --include-ignored --test-threads=1
```

The portfolio read tests answer for service-asset, service-security and service-cryptocurrency with stand-ins, so
those services don't need to be running.

server's `tests/integration/smoke_test.py` covers every portfolio route end to end, through server. It now also needs
service-asset, service-security and service-cryptocurrency running, with this service pointed at them.
