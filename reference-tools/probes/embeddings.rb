# Embeddings from the Reference's model, through Retrieval::Embedder:
#
# - document: embed_document(text), as EmbedPassagesJob stores it
# - query: embed_query(text), which adds the bge query prefix
#
# Each case records the token IDs the pipeline's tokenizer produced (after
# truncation to the model's maximum length) and the vector as stored:
# little-endian float32 (Passage.pack_embedding), hex-encoded. Inputs are the
# seed's Passages, the queries used by the golden Retrieval cases and edge
# cases. For seed Passages the probe also checks the stored embedding equals
# a fresh one, so the vectors match what the database holds.
require_relative "frame"

embedder = Retrieval.embedder
abort "embeddings probe: model not installed" unless Retrieval::Embedder.installed?

def token_ids(embedder, kind, text)
  pipeline = embedder.send(:pipeline, kind)
  pipeline.instance_variable_get(:@tokenizer).(text, padding: true, truncation: true)[:input_ids].first
end

def vector_hex(vector)
  Passage.pack_embedding(vector).unpack1("H*")
end

documents = Passage.order(:id).map do |passage|
  stored = passage.embedding.unpack1("H*")
  fresh = vector_hex(embedder.embed_document(passage.embedding_input))
  abort "embeddings probe: passage #{passage.id} stored embedding differs from a fresh one" unless stored == fresh
  passage.embedding_input
end

edge = [
  "", " ", "a", "Hello, World!", "HELLO world", "café naïve Ångström", "日本語のテキスト", "👩\u{200D}💻 emoji 🇯🇵",
  "tabs\tand\nnewlines\r\n", "don't stop-believing", "C++ & Rust's \"borrow\" checker", "\u{00A0}nbsp\u{3000}",
  ("token " * 600).strip, ("supercalifragilistic" * 40)
]

queries = [
  "sourdough starter feeding", "how do I roll back a kubernetes deployment", "tomato watering", "Kyoto",
  "borrow checker", "tax receipts", "bake sale", "日本語", "", "the", "packing for a trip", "meeting agenda"
]

cases = (documents + edge).uniq.map do |text|
  { "input" => { "kind" => "document", "text" => text },
    "expected" => { "token_ids" => token_ids(embedder, :document, text), "vector" => vector_hex(embedder.embed_document(text)) } }
end
(queries + edge).uniq.each do |text|
  prefixed = Retrieval::Embedder::QUERY_PREFIX + text
  cases << { "input" => { "kind" => "query", "text" => text },
             "expected" => { "token_ids" => token_ids(embedder, :query, prefixed), "vector" => vector_hex(embedder.embed_query(text)) } }
end
cases << { "input" => { "kind" => "model_key" }, "expected" => embedder.model_key }

Probe.emit(cases)
