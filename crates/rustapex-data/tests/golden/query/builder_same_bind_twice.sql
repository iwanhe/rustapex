select "id" from "purchase_requests" where "requested_by_department" = $1 and "approver_department" <> $2
-- $1: item department
-- $2: item department
