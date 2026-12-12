select "id", "request_number" from "purchase_requests" where "requested_by" = $1
-- $1: application User
