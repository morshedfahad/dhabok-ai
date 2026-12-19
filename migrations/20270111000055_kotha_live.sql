-- Kotha ko live: talking with a realtime voice model (gpt-realtime and
-- gpt-realtime-mini on Azure OpenAI), hands-free, with interruptions.
--
-- 1. Model kind `realtime` (Azure OpenAI only). Its voice is one of the
--    realtime voices (`marin`, `cedar`, …).
-- 2. Realtime models count text and audio tokens separately and at
--    different prices: input_price and output_price stay the text prices
--    (US dollars per million tokens); audio_input_price and
--    audio_output_price are the audio prices. Other kinds leave them at 0.

ALTER TABLE ai_models DROP CONSTRAINT ai_models_kind_check;
ALTER TABLE ai_models ADD CONSTRAINT ai_models_kind_check
    CHECK (kind IN ('chat', 'embedding', 'speech_to_text', 'text_to_speech', 'image', 'realtime'));

ALTER TABLE ai_models
    ADD COLUMN audio_input_price  numeric(12, 6) NOT NULL DEFAULT 0 CHECK (audio_input_price >= 0),
    ADD COLUMN audio_output_price numeric(12, 6) NOT NULL DEFAULT 0 CHECK (audio_output_price >= 0);
