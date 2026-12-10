-- Kotha ko: the voice assistant, and more model kinds.
--
-- 1. An Azure OpenAI resource can now hold listening (speech_to_text),
--    speaking (text_to_speech) and picture (image) models next to its chat
--    models, with the same key. A speaking model there reads with one of the
--    provider's voices (`voice`); Azure Speech models keep the voice in the
--    deployment name.
-- 2. Picture models: their price (input_price) is US dollars per 1,000
--    pictures; each picture is recorded as 1,000 units.
-- 3. Usage purposes `assistant` (Kotha ko's replies) and `image`.

ALTER TABLE ai_models DROP CONSTRAINT ai_models_kind_check;
ALTER TABLE ai_models ADD CONSTRAINT ai_models_kind_check
    CHECK (kind IN ('chat', 'embedding', 'speech_to_text', 'text_to_speech', 'image'));

ALTER TABLE ai_models ADD COLUMN voice text
    CHECK (voice IS NULL OR voice ~ '^[a-z]{2,20}$');

ALTER TABLE ai_usage DROP CONSTRAINT ai_usage_purpose_check;
ALTER TABLE ai_usage ADD CONSTRAINT ai_usage_purpose_check
    CHECK (purpose IN ('test', 'agent', 'knowledge', 'workflow', 'planner', 'task', 'widget',
                       'voice', 'assistant', 'image'));
ALTER TABLE ai_usage DROP CONSTRAINT ai_usage_tenant_check;
ALTER TABLE ai_usage ADD CONSTRAINT ai_usage_tenant_check
    CHECK ((purpose IN ('agent', 'knowledge', 'workflow', 'planner', 'task', 'widget', 'voice',
                        'assistant', 'image')) = (tenant_id IS NOT NULL));
