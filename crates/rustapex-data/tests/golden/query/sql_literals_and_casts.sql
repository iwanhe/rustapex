SELECT amount::NUMERIC(12,2) AS amount, ':P10_NOT_A_BIND' AS label FROM purchase_requests WHERE status = 'OPEN' AND title ILIKE '%' || $1 || '%'
-- $1: item search
