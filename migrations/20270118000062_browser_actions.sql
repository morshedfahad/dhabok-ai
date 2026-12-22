-- Browser actions: a built-in tool, `browser_act`, that opens a page in the
-- isolated browser worker, runs a few steps on it (click, fill, select,
-- check, press, wait) and returns what each step did and the page after
-- them, so agents can use forms and buttons. Same guard as `browser_read`:
-- pages and frames only on the allowed domains, public addresses only.
-- Added switched off and needing approval in goals; staff decide in
-- Admin → Tools.
--
-- Additive only.

ALTER TABLE tools DROP CONSTRAINT tools_kind_check;
ALTER TABLE tools ADD CONSTRAINT tools_kind_check
    CHECK (kind IN ('http', 'google_calendar_events', 'google_drive_search', 'google_drive_read',
                    'browser_read', 'browser_act', 'supplier_search', 'supplier_add', 'mcp'));

INSERT INTO tools (id, key, kind, name, summary, description, method, url_template, parameters,
                   sort_order, requires_approval)
VALUES (gen_random_uuid(), 'browser_act', 'browser_act',
        '{"en": "Web page actions", "bn-BD": "ওয়েব পেজে কাজ"}',
        '{"en": "Opens a web page, clicks, types and fills forms, then reads the result.", "bn-BD": "ওয়েব পেজ খুলে ক্লিক করে, লেখে ও ফর্ম পূরণ করে, তারপর ফলাফল পড়ে।"}',
        'Opens an https:// web page in a real browser, then does the given steps in order: click a button or link, fill a field, select an option, check or uncheck a box, press a key, or wait. Elements are found by their label, placeholder or visible text. Returns what each step did and the page text afterwards. Read the page first to learn the labels. Only sites on the platform''s allowed list can be opened.',
        'POST', 'https://browser.internal/act',
        '[{"name": "url", "type": "string", "description": "The full https:// address of the page.", "required": true}, {"name": "steps", "type": "array", "description": "The steps to do on the page, in order.", "required": true}]',
        111, true)
ON CONFLICT (key) DO NOTHING;
