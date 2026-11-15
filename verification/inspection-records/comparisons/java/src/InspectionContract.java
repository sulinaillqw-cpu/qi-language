import java.io.IOException;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.Comparator;
import java.util.HashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;

final class InspectionContract {
    record Draft(String title, String category, String status, String notes) {
        Map<String, Object> json() {
            return JsonCodec.map("title", title, "category", category, "status", status, "notes", notes);
        }
    }
    record Record(long id, Draft draft) {
        Map<String, Object> json() {
            Map<String, Object> result = JsonCodec.map("id", id);
            result.putAll(draft.json());
            return result;
        }
    }
    record Snapshot(long nextId, List<Record> records) {
        Snapshot { records = List.copyOf(records); }
        Map<String, Object> json() {
            return JsonCodec.map("format_version", 1, "next_id", nextId,
                "records", records.stream().map(Record::json).toList());
        }
    }
    record Applied(Snapshot snapshot, Object output, boolean mutating) {}

    static Snapshot empty() { return new Snapshot(1, List.of()); }

    static void keys(Map<String, Object> object, String... names) {
        if (!object.keySet().equals(Set.of(names))) throw JsonCodec.input("InvalidShape");
    }

    static Draft draft(Object value) {
        Map<String, Object> object = JsonCodec.object(value);
        keys(object, "title", "category", "status", "notes");
        String title = JsonCodec.text(object.get("title"));
        String category = JsonCodec.text(object.get("category"));
        String notes = JsonCodec.text(object.get("notes"));
        Object status = object.get("status");
        if (!"open".equals(status) && !"resolved".equals(status)) throw JsonCodec.input("InvalidStatus");
        validateText(title, 120, true, "InvalidTitle");
        validateText(category, 40, true, "InvalidCategory");
        validateText(notes, 2000, false, "InvalidNotes");
        return new Draft(title, category, (String) status, notes);
    }

    private static void validateText(String text, int maximum, boolean required, String code) {
        JsonCodec.scalar(text);
        boolean invalid = text.codePointCount(0, text.length()) > maximum || text.indexOf('\0') >= 0;
        if (required) {
            invalid |= text.isEmpty() || text.indexOf('\r') >= 0 || text.indexOf('\n') >= 0
                || text.chars().allMatch(character -> character == ' ' || character == '\t');
        }
        if (invalid) throw JsonCodec.business(code);
    }

    static Snapshot restore(Object value) {
        Map<String, Object> object = JsonCodec.object(value);
        keys(object, "format_version", "next_id", "records");
        if (JsonCodec.integer(object.get("format_version")) != 1) {
            throw JsonCodec.input("UnsupportedFormatVersion");
        }
        long nextId = JsonCodec.integer(object.get("next_id"));
        if (nextId <= 0) throw JsonCodec.business("InvalidNextId");
        List<Object> rawRecords = JsonCodec.array(object.get("records"));
        if (rawRecords.size() > 1000) throw JsonCodec.business("RecordLimitExceeded");
        List<Record> records = new ArrayList<>();
        Set<Long> ids = new HashSet<>();
        long maximumId = 0;
        for (Object raw : rawRecords) {
            Map<String, Object> record = JsonCodec.object(raw);
            keys(record, "id", "title", "category", "status", "notes");
            long id = JsonCodec.integer(record.get("id"));
            if (id <= 0 || id == Long.MAX_VALUE) throw JsonCodec.business("InvalidId");
            Map<String, Object> fields = new java.util.LinkedHashMap<>(record);
            fields.remove("id");
            Draft draft = draft(fields);
            if (!ids.add(id)) throw JsonCodec.business("DuplicateId");
            records.add(new Record(id, draft));
            maximumId = Math.max(maximumId, id);
        }
        if (nextId <= 0 || nextId <= maximumId) throw JsonCodec.business("InvalidNextId");
        records.sort(Comparator.comparingLong(Record::id));
        return new Snapshot(nextId, records);
    }

    static Snapshot readSnapshot(Path root, String relative) throws IOException {
        return restore(JsonCodec.read(fixturePath(root, relative)));
    }

    static Path fixturePath(Path root, String relative) {
        Path resolved = root.resolve(relative).normalize().toAbsolutePath();
        if (!resolved.startsWith(root.toAbsolutePath().normalize())) {
            throw new IllegalArgumentException("Fixture path escapes fixture root");
        }
        return resolved;
    }

    static Applied apply(Snapshot before, Map<String, Object> step, Path root) throws IOException {
        String operation = JsonCodec.text(step.get("operation"));
        switch (operation) {
            case "cancel_draft": return new Applied(before, null, false);
            case "export": return new Applied(before, before.json(), false);
            case "import_replace":
                return new Applied(readSnapshot(root, JsonCodec.text(step.get("snapshot"))), null, true);
            case "filter":
                Map<String, Object> query = JsonCodec.object(step.get("query"));
                keys(query, "title_contains", "category", "status");
                String title = JsonCodec.text(query.get("title_contains"));
                String category = optionalText(query.get("category"));
                String status = optionalText(query.get("status"));
                List<Object> matches = new ArrayList<>();
                for (Record record : before.records()) {
                    Draft fields = record.draft();
                    if (fields.title().contains(title) && (category == null || fields.category().equals(category))
                        && (status == null || fields.status().equals(status))) matches.add(record.json());
                }
                return new Applied(before, matches, false);
            case "add":
            case "edit":
                Draft fields = draft(step.get("draft"));
                List<Record> records = new ArrayList<>(before.records());
                if (operation.equals("add")) {
                    if (records.size() >= 1000) throw JsonCodec.business("RecordLimitExceeded");
                    if (before.nextId() == Long.MAX_VALUE) throw JsonCodec.business("IdExhausted");
                    records.add(new Record(before.nextId(), new Draft(fields.title(), fields.category(), "open", fields.notes())));
                    return new Applied(new Snapshot(before.nextId() + 1, records), null, true);
                }
                long id = JsonCodec.integer(step.get("id"));
                for (int index = 0; index < records.size(); index++) {
                    if (records.get(index).id() == id) {
                        records.set(index, new Record(id, fields));
                        return new Applied(new Snapshot(before.nextId(), records), null, true);
                    }
                }
                throw JsonCodec.business("RecordNotFound");
            default: throw new IllegalArgumentException("Unknown operation " + operation);
        }
    }

    private static String optionalText(Object value) { return value == null ? null : JsonCodec.text(value); }
}
