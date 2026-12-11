select "id", "department", "amount" from "purchase_requests" where "department" = $1 and "amount" >= $2
-- $1: item department
-- $2: item min_amount
