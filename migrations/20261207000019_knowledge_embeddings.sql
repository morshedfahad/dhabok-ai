-- Roadmap step 6, part B: search knowledge by meaning.
--
-- 1. AI models get a kind: `chat` (agents' replies) or `embedding` (turns
--    text into vectors). Each kind has its own default model.
-- 2. Each knowledge passage can hold a vector (pgvector, 1536 numbers) and
--    the embedding model that made it. The worker fills them in the
--    background; a change of default embedding model makes it redo them.
--    Until then, search falls back to words alone.
-- 3. Usage gets the purpose `knowledge` (making vectors for an
--    organization's documents and questions), charged like agent replies.
--
-- Additive only.

CREATE EXTENSION IF NOT EXISTS vector;

-- 1. Model kinds; one default per kind.
ALTER TABLE ai_models ADD COLUMN kind text NOT NULL DEFAULT 'chat'
    CHECK (kind IN ('chat', 'embedding'));
DROP INDEX ai_models_one_default;
CREATE UNIQUE INDEX ai_models_one_default ON ai_models (kind) WHERE is_default;

-- 2. Vectors.
ALTER TABLE knowledge_passages
    ADD COLUMN embedding vector(1536),
    ADD COLUMN embedding_model_id uuid REFERENCES ai_models (id) ON DELETE SET NULL,
    ADD CONSTRAINT knowledge_passages_embedding_model
        CHECK ((embedding IS NULL) = (embedding_model_id IS NULL));
CREATE INDEX knowledge_passages_embedding ON knowledge_passages
    USING hnsw (embedding vector_cosine_ops);
GRANT UPDATE (embedding, embedding_model_id) ON knowledge_passages TO dhabok_app;

-- The worker's to-do list: documents with passages that have no vector from
-- `p_model` yet, oldest first, across organizations (only ids, so the worker
-- can then work inside each organization's own scope).
CREATE FUNCTION knowledge_embedding_work(p_model uuid, p_limit integer)
    RETURNS TABLE (tenant_id uuid, workspace_id uuid, document_id uuid, uploaded_by uuid)
    LANGUAGE sql STABLE SECURITY DEFINER SET search_path = pg_catalog, public AS $$
    SELECT d.tenant_id, d.workspace_id, d.id, d.uploaded_by
      FROM knowledge_documents d
     WHERE EXISTS (SELECT 1 FROM knowledge_passages p
                    WHERE p.tenant_id = d.tenant_id AND p.document_id = d.id
                      AND p.embedding_model_id IS DISTINCT FROM p_model)
     ORDER BY d.created_at
     LIMIT least(greatest(p_limit, 1), 100)
$$;
REVOKE ALL ON FUNCTION knowledge_embedding_work(uuid, integer) FROM PUBLIC;
GRANT EXECUTE ON FUNCTION knowledge_embedding_work(uuid, integer) TO dhabok_app;

-- 3. Usage for knowledge.
ALTER TABLE ai_usage DROP CONSTRAINT ai_usage_purpose_check;
ALTER TABLE ai_usage ADD CONSTRAINT ai_usage_purpose_check
    CHECK (purpose IN ('test', 'agent', 'knowledge'));
ALTER TABLE ai_usage DROP CONSTRAINT ai_usage_check1;
ALTER TABLE ai_usage ADD CONSTRAINT ai_usage_tenant_check
    CHECK ((purpose IN ('agent', 'knowledge')) = (tenant_id IS NOT NULL));
