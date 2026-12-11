SELECT r.id, r.amount FROM purchase_requests r WHERE r.department = $1 AND r.amount >= $2 OR r.department = $3 ORDER BY r.amount DESC
-- $1: item department
-- $2: item min_amount
-- $3: item department
