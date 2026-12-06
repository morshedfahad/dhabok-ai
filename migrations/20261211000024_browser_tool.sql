-- Roadmap step 8, part C: reading web pages in a real browser.
--
-- A built-in tool, `browser_read`, opens a page in the isolated browser
-- worker (`apps/browser`) and returns its title and text, so pages built by
-- JavaScript can be read. The page must be on the allowed domains; every
-- request the page makes is checked again by the worker. Added switched
-- off; staff switch it on in Admin → Tools.
--
-- Additive only.

ALTER TABLE tools DROP CONSTRAINT tools_kind_check;
ALTER TABLE tools ADD CONSTRAINT tools_kind_check
    CHECK (kind IN ('http', 'google_calendar_events', 'google_drive_search', 'google_drive_read',
                    'browser_read'));

INSERT INTO tools (id, key, kind, name, summary, description, method, url_template, parameters, sort_order)
VALUES (gen_random_uuid(), 'browser_read', 'browser_read',
        '{"en": "Web page reader", "bn-BD": "ওয়েব পেজ পড়া"}',
        '{"en": "Opens a web page in a browser and reads its text.", "bn-BD": "ব্রাউজারে একটি ওয়েব পেজ খুলে এর লেখা পড়ে।"}',
        'Opens an https:// web page in a real browser (pages built by JavaScript work too) and returns its title and visible text. Only sites on the platform''s allowed list can be opened.',
        'GET', 'https://browser.internal/read',
        '[{"name": "url", "type": "string", "description": "The full https:// address of the page.", "required": true}]',
        110)
ON CONFLICT (key) DO NOTHING;
