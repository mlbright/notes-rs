# Builds the synthetic fixture: committed, invented content that exercises the
# Reference's data paths. Nothing here comes from real notes.
#
# Run only through parity/build-seed, which starts from empty fixture
# databases. Records are created through the models, so callbacks (versions,
# Passages, embeddings, Active Storage analysis) run as they do in production;
# jobs run inline so the result does not depend on a queue worker. The clock
# is fixed per record, so timestamps are the same on every build.
require "active_support/testing/time_helpers"
require "zlib"

include ActiveSupport::Testing::TimeHelpers

abort "seed.rb: run it in the fixture runtime (reference-tools/reference)" unless
  Rails.env.production? && ENV["SECRET_KEY_BASE"] == File.read(File.expand_path("test-secret-key-base", __dir__)).strip
abort "seed.rb: the fixture databases must be empty" if User.exists? || Note.exists?

ActiveJob::Base.queue_adapter = :inline

BASE = Time.utc(2026, 1, 5, 9, 0, 0)

# BASE plus the given hours, at an exact microsecond when one is given.
def at(hours, usec = 0)
  BASE + hours.hours + Rational(usec, 1_000_000)
end

# Runs the block with the clock stopped at time, microseconds included
# (travel_to drops them by default).
def clock(time, &)
  travel_to(time, with_usec: true, &)
end

def user(name:, email:, role: :user, password:, token: nil, token_expires_at: nil, session_timeout: nil, uid: nil, provider: nil)
  clock(at(0)) do
    user = User.create!(name:, email:, role:, password:, password_confirmation: password, uid:, provider:,
      session_timeout: session_timeout || 604_800)
    user.update_columns(api_token: token, token_expires_at:) if token
    user
  end
end

def note(owner, hours, usec = 0, tags: [], **attributes)
  clock(at(hours, usec)) do
    note = owner.notes.create!(**attributes)
    tags.each { |tag| note.tags << tag }
    note
  end
end

def edit(note, hours, usec = 0, **attributes)
  clock(at(hours, usec)) { note.update!(**attributes) }
  note
end

# A width x height RGB PNG, so attachments need no binary files in the repo.
def png(width, height)
  chunk = ->(type, data) { [ data.bytesize ].pack("N") + type + data + [ Zlib.crc32(type + data) ].pack("N") }
  rows = (0...height).map { |y| "\x00".b + (0...width).map { |x| [ x * 40 % 256, y * 60 % 256, 128 ].pack("C3") }.join }
  "\x89PNG\r\n\x1a\n".b + chunk.("IHDR", [ width, height, 8, 2, 0, 0, 0 ].pack("NNCCCCC")) +
    chunk.("IDAT", Zlib::Deflate.deflate(rows.join)) + chunk.("IEND", "")
end

def attach(note, hours, key:, filename:, content_type:, data:)
  clock(at(hours)) do
    blob = ActiveStorage::Blob.create_and_upload!(io: StringIO.new(data), filename:, content_type:, key:)
    note.attachments.attach(blob)
  end
end

ada = user(name: "Ada Admin", email: "ada@example.com", role: :admin, password: "fixture-ada-password",
  token: "fixture-token-ada-0000000000000000000000000000000000000000000000000000000001",
  token_expires_at: Time.utc(2099, 1, 1))
bo = user(name: "Bo Builder", email: "bo@example.com", password: "fixture-bo-password",
  token: "fixture-token-bo-00000000000000000000000000000000000000000000000000000000002",
  token_expires_at: Time.utc(2099, 1, 1), session_timeout: 3_600)
cy = user(name: "Cy Collaborator", email: "cy@example.com", password: "fixture-cy-password",
  token: "fixture-token-cy-expired-000000000000000000000000000000000000000000000000003",
  token_expires_at: Time.utc(2026, 1, 1), uid: "google-oauth2-uid-cy", provider: "google_oauth2")
user(name: "Dee Dormant", email: "dee@example.com", password: "fixture-dee-password")

tag = ->(owner, name, color = nil) { clock(at(1)) { owner.tags.create!(name:, **(color ? { color: } : {})) } }
work = tag.(ada, "Work", "#2563eb")
home = tag.(ada, " home ", "#16a34a")
recipes = tag.(ada, "recipes")
ecriture = tag.(ada, "Écriture", "#DB2777")
bo_work = tag.(bo, "work", "#000000")
ideas = tag.(bo, "ideas")

sourdough = note(ada, 2, tags: [ recipes, home ], pinned: true, title: "Sourdough starter schedule", body: <<~MD)
  # Feeding

  Feed the starter twice a day at a 1:1:1 ratio of starter, flour and water.
  Use unbleached bread flour; rye makes it more active.

  ## Morning

  - Discard all but 50 g
  - Add 50 g flour and 50 g water at 26 °C
  - Mark the level with a rubber band

  ## Evening

  Repeat the morning feed. The starter is ready when it doubles within four
  to six hours and passes the float test.

  # Baking day

  Mix the levain the night before. Autolyse for an hour, add salt, then four
  sets of stretch and folds thirty minutes apart. Bulk ferment until the dough
  has risen by half, shape, and retard in the fridge overnight.
MD

kubernetes = note(ada, 3, tags: [ work ], title: "Deploying with Kubernetes", body: <<~MD)
  # Rollout

  ## Checks before deploying

  Run `kubectl get pods -n <namespace>` and confirm every <pod-name> is Ready.
  Then ssh <host> and tail the logs.

  ```sh
  kubectl rollout status deployment/<deployment>

  kubectl describe pod <pod-name>
  # this is a comment inside the fence, not a heading
  ```

  ### Rolling back

  `kubectl rollout undo deployment/<deployment>` returns to the previous ReplicaSet.

  ## After deploying

  Watch the error rate for fifteen minutes before closing the change.

  ## Q&A <draft> / “notes” \u{2028} 'quoted' \\ back

  Characters that JSON encoders escape differently: < > & / \u{2028} \u{2029} and "quotes".
MD

kitchen_sink = note(ada, 4, 123_456, tags: [ work, ecriture ], title: "Markdown kitchen sink", body: <<~MD)
  Setext heading
  ==============

  Second level
  ------------

  ### Closed heading ###

  *emphasis*, **strong**, ***both***, ~~struck~~, ==highlighted==, `code`, snake_case_word and 2*3*4.
  A line ending in a hard wrap
  continues here.

  | Column | Aligned right | Centered |
  |--------|--------------:|:--------:|
  | a      |             1 |    x     |
  | b \\| c |            22 |   *y*    |

  > A quote with a [link](https://example.com/path?a=1&b=2 "Title") and
  > a nested list:
  > - one
  > - two

  1. First
  2. Second
     - nested bullet
     - another

  Autolinks: https://example.com/auto, www.example.org and mail@example.com.
  Unsafe link: [click](javascript:alert(1)) and [data](data:text/html;base64,PHNjcmlwdD4=).
  Raw HTML: <script>alert("x")</script> <b>bold?</b> <img src=x onerror=alert(1)> & ampersand.
  Image: ![a diagram](https://example.com/diagram.png)

  ~~~ruby
  puts "tilde fence"
  ~~~

  Footnote-looking text[^1] stays text.

  [^1]: Not enabled.

  ---

  Trailing paragraph after a rule.
MD

unicode = note(ada, 5, 999_999, tags: [ ecriture ], title: "Ünïcödé — 日本語 🎌", body: <<~MD)
  # Café crème

  Combining: e\u{0301} versus é. Non-breaking\u{00A0}space and zero\u{200B}width space.
  Emoji: 👩\u{200D}💻 🏳\u{FE0F}\u{200D}🌈 👍🏽 and a flag 🇯🇵.

  ## 日本語の段落

  京都の秋は紅葉が美しい。清水寺と嵐山を訪れた。

  ## עברית ועربية

  שלום עולם. مرحبا بالعالم.

  Math: ∑ x² ≥ 0, arrows → ⇒, quotes “curly” ‘single’ «guillemets».
MD

long_paragraph = ("Tomatoes need deep, infrequent watering and full sun. " * 40).strip
long_word = "Supercalifragilistic" * 90
long = note(ada, 6, tags: [ home ], title: "Growing tomatoes", body: <<~MD)
  #{"Plant out after the last frost. Café-style cherry tomatoes ripen first; " * 6}é at the boundary.

  ## Watering

  #{long_paragraph}

  ## A very long word

  #{long_word}
MD

checklist = note(ada, 7, checklist: true, title: "Packing list", body: <<~MD)
  - [ ] passport
  - [x] adapter plug
  - [ ] rain jacket

  - [X] tickets printed
  sunscreen
MD

note(ada, 8, title: "Title only, no body", body: nil)
note(ada, 9, title: nil, body: "A note without a title.\nSecond line.")
note(ada, 10, title: "   ", body: "Whitespace title")
note(ada, 11, title: "CRLF endings", body: "# Windows\r\n\r\nLine one\r\nLine two\r\n")

kyoto = note(ada, 12, tags: [ home ], title: "Kyoto trip ideas", body: <<~MD)
  Visit Fushimi Inari early in the morning before the crowds, then walk up
  through the torii gates. Take the train to Arashiyama for the bamboo grove.
  Book a ryokan with a kaiseki dinner.
MD
clock(at(13)) { kyoto.archive! }

taxes = note(ada, 14, tags: [ work ], title: "Tax return checklist", body: "Gather receipts, the annual statement and donation records.")
note(ada, 15, title: "Trashed scratch one", body: "Safe to delete.").then { |n| clock(at(16)) { n.soft_delete! } }
note(ada, 17, title: "Trashed scratch two", body: "Also in the trash.").then { |n| clock(at(18)) { n.soft_delete! } }

versioned = note(ada, 20, title: "Meeting agenda", body: "1. Budget")
edit(versioned, 21, body: "1. Budget\n2. Hiring")
edit(versioned, 22, title: "Meeting agenda (final)")
edit(versioned, 23, 500_000, body: "1. Budget\n2. Hiring\n3. Office move")

grocery = note(ada, 24, tags: [ home ], title: "Shared grocery list", body: "- oat milk\n- lemons\n- basil")
clock(at(25)) { grocery.shares.create!(user: bo) }

with_files = note(ada, 26, tags: [ work ], title: "Whiteboard photos", body: "Photos from the planning session.")
attach(with_files, 27, key: "fixture0blob0image0000001", filename: "whiteboard.png", content_type: "image/png", data: png(3, 2))
attach(with_files, 28, key: "fixture0blob0text00000002", filename: "minutes – draft.txt", content_type: "text/plain",
  data: "Minutes\nDecisions: ship it.\n")
attach(with_files, 29, key: "fixture0blob0pdf000000003", filename: "plan.pdf", content_type: "application/pdf",
  data: "%PDF-1.4\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n2 0 obj<</Type/Pages/Kids[]/Count 0>>endobj\ntrailer<</Root 1 0 R>>\n%%EOF\n")

note(ada, 30, max_size: 64, title: "Small limit", body: "This body stays under its 64 character limit.")

# Enough short notes to need a second page of results.
25.times do |i|
  note(ada, 40 + i, title: format("Daily log %02d", i + 1), body: "Stand-up notes for day #{i + 1}: reviewed the queue and paired on tests.")
end

# Bo's notes: one private, one shared with Ada.
note(bo, 31, tags: [ ideas ], title: "Rust ownership", body: <<~MD)
  # Borrowing

  A value has one owner. References borrow it: many shared borrows or one
  mutable borrow, never both. The borrow checker enforces this at compile time.
MD
note(bo, 32, tags: [ bo_work ], title: "Bo's private plan", body: "Nobody else can read this.")
retro = note(bo, 33, title: "Team retro", body: "What went well: the sourdough bake sale raised money for the trip.")
clock(at(34)) { retro.shares.create!(user: ada) }
note(cy, 35, title: "Cy's note", body: "Owned by a user whose old Google identity no longer signs in.")

edit(sourdough, 36, 250, body: sourdough.body + "\nKeep a backup starter in the fridge.\n")

counts = {
  users: User.count, notes: Note.count, tags: Tag.count, shares: Share.count, note_versions: NoteVersion.count,
  passages: Passage.count, embedded: Passage.where(embedding_model: Retrieval.embedder.model_key).count,
  blobs: ActiveStorage::Blob.count
}
abort "seed.rb: some Passages were not embedded: #{counts}" unless counts[:passages] == counts[:embedded]
puts counts.to_json
