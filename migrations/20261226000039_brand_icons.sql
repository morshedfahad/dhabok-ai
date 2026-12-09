-- Branding managed in the Admin Portal, part 2: the app icon (tab and
-- home-screen icons are made from it) and the share image join the two
-- logos. The share image may be a JPEG photo and up to 1 MB; the admin
-- module keeps each slot to its own types and sizes.
--
-- Widens three checks; nothing is removed.

ALTER TABLE site_assets
    DROP CONSTRAINT site_assets_key_check,
    ADD CONSTRAINT site_assets_key_check
        CHECK (key IN ('logo_light', 'logo_dark', 'app_icon', 'share_image')),
    DROP CONSTRAINT site_assets_content_type_check,
    ADD CONSTRAINT site_assets_content_type_check
        CHECK (content_type IN ('image/png', 'image/webp', 'image/jpeg', 'image/svg+xml')),
    DROP CONSTRAINT site_assets_data_check,
    ADD CONSTRAINT site_assets_data_check
        CHECK (octet_length(data) BETWEEN 1 AND 1048576);
