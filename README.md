# service-portfolio

Owns the portfolio tables in the shared `yield_sync_v1` database:

- `portfolio`, `portfolio_allocation_sector`, `position`
- the `before_insert_position` / `before_update_position` triggers (a portfolio's positions can't add up to more than
  100%)
- the `v_position_detail` view

It also handles every portfolio route. Clients never call it directly: server checks the user's login, then forwards
`/api/portfolio/...` here unchanged, with the service key and the user's id.

## Who owns which tables

Every Yield Sync service shares one MySQL 8 database (`yield_sync_v1`). Each service creates and changes only its own
tables, listed here. It can read the others, but never changes them.

| Service | Owns |
|---|---|
| server | `user`, `user_recovery`, `user_verification` |
| service-asset | `asset`, `sector`, `industry` |
| service-security | `security`, `security_profile`, `security_exchange_ticker`, `security_estimated_earnings_and_revenue`, `filing`, the `filing_*` tables, `sec_filing_info`, `sec_submission_file_hash`, and the `v_asset_security`, `v_security_*` and `v_stock` views |
| service-cryptocurrency | `cryptocurrency`, `cryptocurrency_platform`, `query_cryptocurrency`, the `v_asset_cryptocurrency` view and the `create_cryptocurrency` procedure |
| service-portfolio | `portfolio`, `portfolio_allocation_sector`, `position`, its triggers and the `v_position_detail` view |
| service-candle | `asset_candle` and the `v_candle_*` views |

The code that actually creates each service's tables is its migrations file.

## Deploy order

Its tables and view point at tables other services own, so deploy it after them:

1. server (`user`)
2. service-asset (`asset`, `sector`)
3. service-security (`security`, `security_exchange_ticker`)
4. service-cryptocurrency (`cryptocurrency`)
5. service-portfolio

If any of those tables are missing, it exits with an error that lists them.

## What it does on start

`database_schema::prepare` (`src/database_schema/mod.rs`):

1. Checks the tables above exist.
2. Runs its migrations (`src/database_schema/migration.rs`) that haven't run yet, recorded in
   `service_portfolio_schema_migration`. Every statement in `0001_initial_tables` is `IF NOT EXISTS`, so on a database
   that already has these tables it changes nothing.
3. Drops and recreates `v_position_detail` (`src/database_schema/view.rs`).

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
| GET | `/portfolio/:id` | | portfolio, positions, total allocation and sector totals |
| PUT | `/portfolio/:id` | `{ name }` | the portfolio |
| DELETE | `/portfolio/:id` | | 204 |
| POST | `/portfolio/:id/position` | `{ asset_id \| cik \| coingecko_id, percent_allocation, balance, sector_override? }` | 201 `{ id, asset_id }` (max 150) |
| PUT | `/portfolio/:id/position/:position_id` | any of `{ percent_allocation, balance, sector_override }` | 200. `sector_override: null` clears it |
| DELETE | `/portfolio/:id/position/:position_id` | | 204 |
| GET | `/portfolio/:id/sector-allocation` | | `[{ sector, percent_allocation }]` |
| PUT | `/portfolio/:id/sector-allocation/:sector` | `{ percent_allocation }` | creates or updates the target; targets can't total more than 100 |
| DELETE | `/portfolio/:id/sector-allocation/:sector` | | 204 |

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
| `APP__SERVICE_KEY` | yes | Shared secret. server's `APP__SERVICE_PORTFOLIO__KEY` must be the same value |
| `PORT` | no | Defaults to `8080` |

## Tests

```sh
cargo test
```

runs the service key checks, which need no database. The database tests are ignored by default. Point `APP__DATABASE__URL` at a scratch database where the other services
have already set up their tables, then run:

```sh
cargo test -- --include-ignored --test-threads=1
```

server's `tests/integration/smoke_test.py` covers every portfolio route end to end, through server.
