-- Phase 1 baseline. No product tables yet: those start in Phase 2.
-- Extensions used from Phase 2 onward:
--   citext   case-insensitive email addresses
--   pgcrypto gen_random_bytes() for tokens generated in the database
CREATE EXTENSION IF NOT EXISTS citext;
CREATE EXTENSION IF NOT EXISTS pgcrypto;
