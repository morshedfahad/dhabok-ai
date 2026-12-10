-- YouTube and TikTok: posts can carry a video (MP4, up to 64 MB) as well as
-- a picture. YouTube takes videos only; TikTok a picture or a video.
--
-- Additive only; two constraints on social_media are widened.

ALTER TABLE social_media DROP CONSTRAINT social_media_content_type_check;
ALTER TABLE social_media ADD CONSTRAINT social_media_content_type_check
    CHECK (content_type IN ('image/jpeg', 'image/png', 'video/mp4'));
ALTER TABLE social_media DROP CONSTRAINT social_media_bytes_check;
ALTER TABLE social_media ADD CONSTRAINT social_media_bytes_check
    CHECK (bytes > 0 AND bytes <= CASE WHEN content_type = 'video/mp4' THEN 67108864 ELSE 8388608 END);
