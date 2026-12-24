// json.hpp - small strict JSON reader/writer (no dependencies).
// Numbers keep an exact integer form when they have no fraction/exponent.
// Numeric *strings* are accepted wherever a number is expected, so scenario
// files can share the Rust engine's decimal-string convention.
#pragma once
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <stdexcept>
#include <string>
#include <string_view>
#include <utility>
#include <vector>

namespace sn {

struct Json {
    enum class Kind { Null, Bool, Number, String, Array, Object, Raw };
    Kind kind = Kind::Null;
    bool boolean = false;
    double number = 0.0;
    bool is_int = false;
    long long integer = 0;
    std::string string;  // String payload, or the literal text for Raw
    std::vector<Json> array;
    // Objects keep keys and values in parallel vectors: `vector<pair<string, Json>>`
    // would instantiate a pair of an incomplete type, which Clang rejects.
    std::vector<std::string> keys;
    std::vector<Json> values;

    // ---- reading
    const Json* find(const std::string& key) const {
        if (kind != Kind::Object) return nullptr;
        for (size_t i = 0; i < keys.size(); ++i)
            if (keys[i] == key) return &values[i];
        return nullptr;
    }
    const Json& at(const std::string& key) const {
        const Json* p = find(key);
        if (!p) throw std::runtime_error("missing field '" + key + "'");
        return *p;
    }
    bool has(const std::string& key) const {
        const Json* p = find(key);
        return p && p->kind != Kind::Null;
    }
    const std::string& as_string() const {
        if (kind != Kind::String) throw std::runtime_error("expected a string");
        return string;
    }
    bool as_bool() const {
        if (kind != Kind::Bool) throw std::runtime_error("expected a boolean");
        return boolean;
    }
    const std::vector<Json>& as_array() const {
        if (kind != Kind::Array) throw std::runtime_error("expected an array");
        return array;
    }
    long long as_int() const {
        if (kind != Kind::Number || !is_int) throw std::runtime_error("expected an integer");
        return integer;
    }
    double as_number() const {
        if (kind == Kind::Number) return number;
        if (kind == Kind::String) {
            if (string.empty()) throw std::runtime_error("empty numeric string");
            char* end = nullptr;
            double v = std::strtod(string.c_str(), &end);
            if (end != string.c_str() + string.size()) throw std::runtime_error("invalid number '" + string + "'");
            return v;
        }
        throw std::runtime_error("expected a number");
    }

    // ---- building (used by the report writer)
    static Json raw(std::string literal) {
        Json j;
        j.kind = Kind::Raw;
        j.string = std::move(literal);
        return j;
    }
    static Json str(std::string s) {
        Json j;
        j.kind = Kind::String;
        j.string = std::move(s);
        return j;
    }
    static Json boolean_of(bool b) {
        Json j;
        j.kind = Kind::Bool;
        j.boolean = b;
        return j;
    }
    static Json null() { return Json{}; }
    static Json arr(std::vector<Json> items) {
        Json j;
        j.kind = Kind::Array;
        j.array = std::move(items);
        return j;
    }
    static Json obj(std::vector<std::pair<std::string, Json>> fields) {
        Json j;
        j.kind = Kind::Object;
        for (auto& f : fields) {
            j.keys.push_back(std::move(f.first));
            j.values.push_back(std::move(f.second));
        }
        return j;
    }

    std::string pretty() const {
        std::string out;
        write(out, 0);
        return out;
    }

   private:
    static void quote(const std::string& s, std::string& out) {
        out.push_back('"');
        for (unsigned char c : s) {
            switch (c) {
                case '"': out += "\\\""; break;
                case '\\': out += "\\\\"; break;
                case '\n': out += "\\n"; break;
                case '\r': out += "\\r"; break;
                case '\t': out += "\\t"; break;
                default:
                    if (c < 0x20) {
                        char buf[8];
                        std::snprintf(buf, sizeof buf, "\\u%04x", c);
                        out += buf;
                    } else {
                        out.push_back(static_cast<char>(c));
                    }
            }
        }
        out.push_back('"');
    }

    void write(std::string& out, int lvl) const {
        auto pad = [&](int n) { out.append(static_cast<size_t>(n) * 2, ' '); };
        switch (kind) {
            case Kind::Null: out += "null"; break;
            case Kind::Bool: out += boolean ? "true" : "false"; break;
            case Kind::Number: out += std::to_string(number); break;
            case Kind::Raw: out += string; break;
            case Kind::String: quote(string, out); break;
            case Kind::Array:
                if (array.empty()) {
                    out += "[]";
                    break;
                }
                out += "[\n";
                for (size_t i = 0; i < array.size(); ++i) {
                    if (i) out += ",\n";
                    pad(lvl + 1);
                    array[i].write(out, lvl + 1);
                }
                out += "\n";
                pad(lvl);
                out += "]";
                break;
            case Kind::Object:
                if (keys.empty()) {
                    out += "{}";
                    break;
                }
                out += "{\n";
                for (size_t i = 0; i < keys.size(); ++i) {
                    if (i) out += ",\n";
                    pad(lvl + 1);
                    quote(keys[i], out);
                    out += ": ";
                    values[i].write(out, lvl + 1);
                }
                out += "\n";
                pad(lvl);
                out += "}";
                break;
        }
    }
};

namespace detail {
class JsonParser {
   public:
    explicit JsonParser(std::string_view s) : s_(s) {}

    Json parse() {
        ws();
        Json v = value(0);
        ws();
        if (i_ != s_.size()) fail("trailing characters after JSON value");
        return v;
    }

   private:
    std::string_view s_;
    size_t i_ = 0;

    [[noreturn]] void fail(const std::string& m) const {
        throw std::runtime_error("json error: " + m + " at byte " + std::to_string(i_));
    }
    void ws() {
        while (i_ < s_.size() && (s_[i_] == ' ' || s_[i_] == '\t' || s_[i_] == '\n' || s_[i_] == '\r')) ++i_;
    }
    bool starts(std::string_view w) const { return s_.substr(i_, w.size()) == w; }

    Json value(int depth) {
        if (depth > 64) fail("nesting too deep");
        if (i_ >= s_.size()) fail("unexpected end of input");
        char c = s_[i_];
        Json j;
        if (c == 'n') {
            if (!starts("null")) fail("invalid literal");
            i_ += 4;
        } else if (c == 't') {
            if (!starts("true")) fail("invalid literal");
            i_ += 4;
            j.kind = Json::Kind::Bool;
            j.boolean = true;
        } else if (c == 'f') {
            if (!starts("false")) fail("invalid literal");
            i_ += 5;
            j.kind = Json::Kind::Bool;
        } else if (c == '"') {
            j.kind = Json::Kind::String;
            j.string = string_();
        } else if (c == '[') {
            j = array_(depth);
        } else if (c == '{') {
            j = object_(depth);
        } else if (c == '-' || (c >= '0' && c <= '9')) {
            j = number_();
        } else {
            fail("unexpected character");
        }
        return j;
    }

    Json number_() {
        size_t start = i_;
        if (s_[i_] == '-') ++i_;
        size_t digits_start = i_;
        while (i_ < s_.size() && s_[i_] >= '0' && s_[i_] <= '9') ++i_;
        size_t ndigits = i_ - digits_start;
        if (ndigits == 0) fail("expected digits");
        if (ndigits > 1 && s_[digits_start] == '0') fail("leading zeros are not allowed");
        bool frac = false;
        if (i_ < s_.size() && s_[i_] == '.') {
            frac = true;
            ++i_;
            size_t fs = i_;
            while (i_ < s_.size() && s_[i_] >= '0' && s_[i_] <= '9') ++i_;
            if (i_ == fs) fail("expected digits after '.'");
        }
        if (i_ < s_.size() && (s_[i_] == 'e' || s_[i_] == 'E')) {
            frac = true;
            ++i_;
            if (i_ < s_.size() && (s_[i_] == '+' || s_[i_] == '-')) ++i_;
            size_t es = i_;
            while (i_ < s_.size() && s_[i_] >= '0' && s_[i_] <= '9') ++i_;
            if (i_ == es) fail("expected exponent digits");
        }
        std::string text(s_.substr(start, i_ - start));
        Json j;
        j.kind = Json::Kind::Number;
        j.number = std::strtod(text.c_str(), nullptr);
        if (!frac && ndigits <= 18) {
            j.is_int = true;
            j.integer = std::strtoll(text.c_str(), nullptr, 10);
        }
        return j;
    }

    unsigned hex4() {
        if (i_ + 4 > s_.size()) fail("truncated \\u escape");
        unsigned v = 0;
        for (int k = 0; k < 4; ++k) {
            char c = s_[i_ + static_cast<size_t>(k)];
            unsigned d;
            if (c >= '0' && c <= '9') d = static_cast<unsigned>(c - '0');
            else if (c >= 'a' && c <= 'f') d = static_cast<unsigned>(c - 'a' + 10);
            else if (c >= 'A' && c <= 'F') d = static_cast<unsigned>(c - 'A' + 10);
            else fail("invalid \\u escape");
            v = v * 16 + d;
        }
        i_ += 4;
        return v;
    }

    static void utf8(std::string& out, unsigned cp) {
        if (cp < 0x80) {
            out.push_back(static_cast<char>(cp));
        } else if (cp < 0x800) {
            out.push_back(static_cast<char>(0xC0 | (cp >> 6)));
            out.push_back(static_cast<char>(0x80 | (cp & 0x3F)));
        } else if (cp < 0x10000) {
            out.push_back(static_cast<char>(0xE0 | (cp >> 12)));
            out.push_back(static_cast<char>(0x80 | ((cp >> 6) & 0x3F)));
            out.push_back(static_cast<char>(0x80 | (cp & 0x3F)));
        } else {
            out.push_back(static_cast<char>(0xF0 | (cp >> 18)));
            out.push_back(static_cast<char>(0x80 | ((cp >> 12) & 0x3F)));
            out.push_back(static_cast<char>(0x80 | ((cp >> 6) & 0x3F)));
            out.push_back(static_cast<char>(0x80 | (cp & 0x3F)));
        }
    }

    std::string string_() {
        ++i_;  // opening quote
        std::string out;
        while (true) {
            if (i_ >= s_.size()) fail("unterminated string");
            unsigned char c = static_cast<unsigned char>(s_[i_++]);
            if (c == '"') break;
            if (c < 0x20) fail("control character in string");
            if (c != '\\') {
                out.push_back(static_cast<char>(c));
                continue;
            }
            if (i_ >= s_.size()) fail("unterminated escape");
            char e = s_[i_++];
            switch (e) {
                case '"': out.push_back('"'); break;
                case '\\': out.push_back('\\'); break;
                case '/': out.push_back('/'); break;
                case 'b': out.push_back('\b'); break;
                case 'f': out.push_back('\f'); break;
                case 'n': out.push_back('\n'); break;
                case 'r': out.push_back('\r'); break;
                case 't': out.push_back('\t'); break;
                case 'u': {
                    unsigned hi = hex4();
                    if (hi >= 0xD800 && hi < 0xDC00) {
                        if (!starts("\\u")) fail("lone surrogate");
                        i_ += 2;
                        unsigned lo = hex4();
                        if (lo < 0xDC00 || lo >= 0xE000) fail("invalid surrogate pair");
                        utf8(out, 0x10000 + ((hi - 0xD800) << 10) + (lo - 0xDC00));
                    } else if (hi >= 0xDC00 && hi < 0xE000) {
                        fail("lone surrogate");
                    } else {
                        utf8(out, hi);
                    }
                    break;
                }
                default: fail("invalid escape");
            }
        }
        return out;
    }

    Json array_(int depth) {
        ++i_;
        Json j;
        j.kind = Json::Kind::Array;
        ws();
        if (i_ < s_.size() && s_[i_] == ']') {
            ++i_;
            return j;
        }
        while (true) {
            ws();
            j.array.push_back(value(depth + 1));
            ws();
            if (i_ >= s_.size()) fail("unterminated array");
            if (s_[i_] == ',') {
                ++i_;
            } else if (s_[i_] == ']') {
                ++i_;
                break;
            } else {
                fail("expected ',' or ']'");
            }
        }
        return j;
    }

    Json object_(int depth) {
        ++i_;
        Json j;
        j.kind = Json::Kind::Object;
        ws();
        if (i_ < s_.size() && s_[i_] == '}') {
            ++i_;
            return j;
        }
        while (true) {
            ws();
            if (i_ >= s_.size() || s_[i_] != '"') fail("expected object key");
            std::string k = string_();
            for (const auto& existing : j.keys)
                if (existing == k) fail("duplicate key '" + k + "'");
            ws();
            if (i_ >= s_.size() || s_[i_] != ':') fail("expected ':'");
            ++i_;
            ws();
            Json v = value(depth + 1);
            j.keys.push_back(std::move(k));
            j.values.push_back(std::move(v));
            ws();
            if (i_ >= s_.size()) fail("unterminated object");
            if (s_[i_] == ',') {
                ++i_;
            } else if (s_[i_] == '}') {
                ++i_;
                break;
            } else {
                fail("expected ',' or '}'");
            }
        }
        return j;
    }
};
}  // namespace detail

inline Json parse_json(std::string_view text) { return detail::JsonParser(text).parse(); }

}  // namespace sn
