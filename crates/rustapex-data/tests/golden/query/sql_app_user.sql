SELECT id, request_number FROM purchase_requests WHERE requested_by = $1 AND ($2 IS NULL OR status = $2)
-- $1: application User
-- $2: item status
