import com.fasterxml.jackson.core.JsonFactory;
import com.fasterxml.jackson.core.JsonGenerator;
import com.fasterxml.jackson.core.JsonParser;
import com.fasterxml.jackson.core.JsonToken;
import com.fasterxml.jackson.core.StreamReadConstraints;
import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.nio.ByteBuffer;
import java.nio.charset.CharacterCodingException;
import java.nio.charset.CodingErrorAction;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;

final class JsonCodec {
    static final int MAX_BYTES = 16 * 1024 * 1024;
    record NumberToken(String text) {}
    static final class Failure extends RuntimeException {
        private static final long serialVersionUID = 1L;
        final String code;
        final String layer;
        Failure(String code, String layer) {
            super(code);
            this.code = code;
            this.layer = layer;
        }
    }
    private static final JsonFactory FACTORY = JsonFactory.builder()
        .streamReadConstraints(StreamReadConstraints.builder().maxNestingDepth(128)
            .maxStringLength(MAX_BYTES).maxNumberLength(MAX_BYTES).build()).build();

    static Object read(Path path) throws IOException {
        try (var input = Files.newInputStream(path)) {
            return parse(input.readNBytes(MAX_BYTES + 1));
        }
    }

    static Object parse(byte[] bytes) {
        if (bytes.length > MAX_BYTES) throw input("ImportTooLarge");
        String text;
        try {
            text = StandardCharsets.UTF_8.newDecoder()
                .onMalformedInput(CodingErrorAction.REPORT)
                .onUnmappableCharacter(CodingErrorAction.REPORT)
                .decode(ByteBuffer.wrap(bytes)).toString();
        } catch (CharacterCodingException error) {
            throw input("InvalidUtf8");
        }
        try (JsonParser parser = FACTORY.createParser(text)) {
            JsonToken token = parser.nextToken();
            if (token == null) throw input("InvalidJson");
            Object value = value(parser, token);
            if (parser.nextToken() != null) throw input("InvalidJson");
            return value;
        } catch (IOException error) {
            throw input("InvalidJson");
        }
    }

    private static Object value(JsonParser parser, JsonToken token) throws IOException {
        switch (token) {
            case START_OBJECT:
                Map<String, Object> object = new LinkedHashMap<>();
                while (parser.nextToken() != JsonToken.END_OBJECT) {
                    if (parser.currentToken() != JsonToken.FIELD_NAME) throw input("InvalidJson");
                    String key = scalar(parser.currentName());
                    if (object.containsKey(key)) throw input("DuplicateJsonKey");
                    JsonToken next = parser.nextToken();
                    if (next == null) throw input("InvalidJson");
                    object.put(key, value(parser, next));
                }
                return object;
            case START_ARRAY:
                List<Object> array = new ArrayList<>();
                JsonToken next;
                while ((next = parser.nextToken()) != JsonToken.END_ARRAY) {
                    if (next == null) throw input("InvalidJson");
                    array.add(value(parser, next));
                }
                return array;
            case VALUE_STRING: return scalar(parser.getText());
            case VALUE_NUMBER_INT:
            case VALUE_NUMBER_FLOAT: return new NumberToken(parser.getText());
            case VALUE_TRUE: return true;
            case VALUE_FALSE: return false;
            case VALUE_NULL: return null;
            default: throw input("InvalidJson");
        }
    }

    static String scalar(String text) {
        for (int index = 0; index < text.length(); index++) {
            char character = text.charAt(index);
            if (Character.isHighSurrogate(character)) {
                if (++index >= text.length() || !Character.isLowSurrogate(text.charAt(index))) {
                    throw input("InvalidUnicodeScalar");
                }
            } else if (Character.isLowSurrogate(character)) {
                throw input("InvalidUnicodeScalar");
            }
        }
        return text;
    }

    static Failure input(String code) { return new Failure(code, "input"); }
    static Failure business(String code) { return new Failure(code, "business"); }

    static byte[] encode(Object value) {
        try {
            ByteArrayOutputStream bytes = new ByteArrayOutputStream();
            try (JsonGenerator generator = FACTORY.createGenerator(bytes)) {
                write(generator, value);
            }
            return bytes.toByteArray();
        } catch (IOException error) {
            throw new IllegalStateException(error);
        }
    }

    private static void write(JsonGenerator generator, Object value) throws IOException {
        if (value == null) generator.writeNull();
        else if (value instanceof Map<?, ?> object) {
            generator.writeStartObject();
            for (var entry : object.entrySet()) {
                generator.writeFieldName((String) entry.getKey());
                write(generator, entry.getValue());
            }
            generator.writeEndObject();
        } else if (value instanceof List<?> array) {
            generator.writeStartArray();
            for (Object element : array) write(generator, element);
            generator.writeEndArray();
        } else if (value instanceof String text) generator.writeString(scalar(text));
        else if (value instanceof NumberToken number) generator.writeNumber(number.text());
        else if (value instanceof Boolean bool) generator.writeBoolean(bool);
        else if (value instanceof Long number) generator.writeNumber(number);
        else if (value instanceof Integer number) generator.writeNumber(number);
        else if (value instanceof Double number) generator.writeNumber(number);
        else throw new IllegalArgumentException("Unsupported JSON value " + value.getClass());
    }

    static Object plain(Object value) { return parse(encode(value)); }

    @SuppressWarnings("unchecked")
    static Map<String, Object> object(Object value) {
        if (!(value instanceof Map<?, ?>)) throw input("InvalidShape");
        return (Map<String, Object>) value;
    }

    @SuppressWarnings("unchecked")
    static List<Object> array(Object value) {
        if (!(value instanceof List<?>)) throw input("InvalidType");
        return (List<Object>) value;
    }

    static String text(Object value) {
        if (!(value instanceof String text)) throw input("InvalidType");
        return text;
    }

    static long integer(Object value) {
        if (!(value instanceof NumberToken number) || !number.text().matches("-?(0|[1-9][0-9]*)")) {
            throw input("InvalidInteger");
        }
        try { return Long.parseLong(number.text()); }
        catch (NumberFormatException error) { throw input("InvalidInteger"); }
    }

    static Map<String, Object> map(Object... entries) {
        Map<String, Object> object = new LinkedHashMap<>();
        for (int index = 0; index < entries.length; index += 2) {
            object.put((String) entries[index], entries[index + 1]);
        }
        return object;
    }
}
