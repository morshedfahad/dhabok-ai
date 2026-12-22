-- Tools on MCP servers (Model Context Protocol). Staff point Dhabok at a
-- remote MCP server in the Admin Portal and add the tools they want; each
-- becomes a tool of kind `mcp`, off until switched on, that agents use like
-- any other (same limits, approvals and call log). The server's address is
-- the tool's address; its key, if any, is sealed like other tool secrets.
--
-- Additive only.

ALTER TABLE tools
    -- The tool's name on its MCP server.
    ADD COLUMN mcp_tool text CHECK (char_length(mcp_tool) BETWEEN 1 AND 128),
    -- The JSON schema of its arguments, as the server gave it.
    ADD COLUMN input_schema jsonb CHECK (jsonb_typeof(input_schema) = 'object');

ALTER TABLE tools DROP CONSTRAINT tools_kind_check;
ALTER TABLE tools ADD CONSTRAINT tools_kind_check
    CHECK (kind IN ('http', 'google_calendar_events', 'google_drive_search', 'google_drive_read',
                    'browser_read', 'supplier_search', 'supplier_add', 'mcp'));
ALTER TABLE tools ADD CONSTRAINT tools_mcp_check
    CHECK ((kind = 'mcp') = (mcp_tool IS NOT NULL AND input_schema IS NOT NULL));
