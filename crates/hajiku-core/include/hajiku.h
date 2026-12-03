/*
 * Hajiku デスクトップ版 共通コアの C ABI (crates/hajiku-core/src/ffi.rs)
 *
 * - 文字列はすべて UTF-8
 * - hajiku_session_take_commit / hajiku_default_*_dir の戻り値は hajiku_string_free で解放する
 * - それ以外の const char* の戻り値はライブラリが持っていて、次にそのセッションを変更する呼び出しまで有効
 * - 1 つのセッションを複数のスレッドから同時に呼ばないこと (エンジンは複数セッションで共有してよい)
 */
#ifndef HAJIKU_H
#define HAJIKU_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct HajikuEngine HajikuEngine;
typedef struct HajikuSession HajikuSession;

/* 修飾キー */
enum {
    HAJIKU_MOD_SHIFT = 1,
    HAJIKU_MOD_CTRL = 2,
    HAJIKU_MOD_ALT = 4,
    HAJIKU_MOD_SUPER = 8,
};

/* 特殊キー (hajiku_session_key_special の key / hajiku_session_take_forward の値) */
enum {
    HAJIKU_KEY_BACKSPACE = 1,
    HAJIKU_KEY_DELETE = 2,
    HAJIKU_KEY_ENTER = 3,
    HAJIKU_KEY_ESCAPE = 4,
    HAJIKU_KEY_TAB = 5,
    HAJIKU_KEY_SPACE = 6,
    HAJIKU_KEY_LEFT = 7,
    HAJIKU_KEY_RIGHT = 8,
    HAJIKU_KEY_UP = 9,
    HAJIKU_KEY_DOWN = 10,
    HAJIKU_KEY_HOME = 11,
    HAJIKU_KEY_END = 12,
    HAJIKU_KEY_PAGE_UP = 13,
    HAJIKU_KEY_PAGE_DOWN = 14,
    HAJIKU_KEY_F6 = 16,
    HAJIKU_KEY_F7 = 17,
    HAJIKU_KEY_F8 = 18,
    HAJIKU_KEY_F9 = 19,
    HAJIKU_KEY_F10 = 20,
    HAJIKU_KEY_HENKAN = 30,         /* 変換 */
    HAJIKU_KEY_MUHENKAN = 31,       /* 無変換 */
    HAJIKU_KEY_KANA = 32,           /* ひらがな/カタカナ */
    HAJIKU_KEY_EISU = 33,           /* 英数 */
    HAJIKU_KEY_ZENKAKU_HANKAKU = 34 /* 半角/全角 */
};

/* オンスクリーンキーボードの面 */
enum {
    HAJIKU_OSK_KANA = 0,
    HAJIKU_OSK_ALPHA = 1,
    HAJIKU_OSK_NUM = 2,
    HAJIKU_OSK_QWERTY = 3,
    HAJIKU_OSK_QWERTY_NUM = 4,
    HAJIKU_OSK_QWERTY_SYM = 5,
};

/* フリック方向 */
enum { HAJIKU_DIR_C = 0, HAJIKU_DIR_L = 1, HAJIKU_DIR_U = 2, HAJIKU_DIR_R = 3, HAJIKU_DIR_D = 4 };

/* 物理キーボードの入力モード */
enum { HAJIKU_INPUT_HIRAGANA = 0, HAJIKU_INPUT_DIRECT = 1 };

typedef struct HajikuPreedit {
    uint32_t cursor_bytes;   /* カーソル位置 (UTF-8 バイト) */
    uint32_t cursor_utf16;   /* カーソル位置 (UTF-16 単位) */
    uint32_t has_highlight;  /* 変換中の候補の範囲があるか */
    uint32_t hl_start_bytes;
    uint32_t hl_end_bytes;
    uint32_t hl_start_utf16;
    uint32_t hl_end_utf16;
} HajikuPreedit;

typedef struct HajikuOskState {
    int32_t mode;           /* HAJIKU_OSK_* */
    int32_t input_mode;     /* HAJIKU_INPUT_* */
    uint32_t composing;
    uint32_t toggling;
    uint32_t cursor_next;   /* → キーが「確定 / カーソル右」 */
    uint32_t cycle_enabled; /* ↺ ↻ が効く */
    uint32_t modifiable;    /* 小゛゜ が効く (効かない時は ^_^) */
    uint32_t shift;         /* 0 = なし, 1 = 1文字, 2 = ロック */
} HajikuOskState;

/* ---- エンジン (辞書・学習・ユーザ辞書。プロセスに1つ) ---- */

/* dict_dir: dict.db と conn.bin の場所 / user_dir: learn.db と user.db (無ければ作る)。
 * 辞書が開けなくても NULL にはならない (かなのまま確定はできる)。理由は hajiku_engine_error */
HajikuEngine *hajiku_engine_new(const char *dict_dir, const char *user_dir);
const char *hajiku_engine_error(const HajikuEngine *engine); /* 問題なければ NULL */
void hajiku_engine_free(HajikuEngine *engine);
int32_t hajiku_engine_user_dict_add(HajikuEngine *engine, const char *reading, const char *surface);
int32_t hajiku_engine_user_dict_import(HajikuEngine *engine, const uint8_t *data, size_t len);
void hajiku_engine_clear_learning(HajikuEngine *engine);

char *hajiku_default_dict_dir(void);
char *hajiku_default_user_dir(void);
const char *hajiku_version(void);
void hajiku_string_free(char *s);

/* ---- セッション (入力欄ごと) ---- */

HajikuSession *hajiku_session_new(HajikuEngine *engine);
void hajiku_session_free(HajikuSession *session);

/* 物理キー。戻り値 1: 処理した / 0: アプリへそのまま送る。codepoint は Shift 適用済みの文字 */
int32_t hajiku_session_key_char(HajikuSession *s, uint32_t codepoint, uint32_t mods);
int32_t hajiku_session_key_special(HajikuSession *s, uint32_t key, uint32_t mods);

/* オンスクリーンキーボード (idx はその面のキーの添字。並びは keys.rs の layout()) */
void hajiku_session_osk_tap(HajikuSession *s, uint32_t idx);
void hajiku_session_osk_flick(HajikuSession *s, uint32_t idx, uint32_t dir);
int32_t hajiku_session_osk_long_press(HajikuSession *s, uint32_t idx);
void hajiku_session_osk_set_mode(HajikuSession *s, int32_t mode);
void hajiku_session_osk_state(const HajikuSession *s, HajikuOskState *out);
int32_t hajiku_session_tick(HajikuSession *s); /* トグルの時間切れ。1: 表示を更新 */

void hajiku_session_select_candidate(HajikuSession *s, uint32_t idx);
void hajiku_session_insert_text(HajikuSession *s, const char *text);
void hajiku_session_commit_all(HajikuSession *s);
void hajiku_session_focus_out(HajikuSession *s); /* 未確定を確定して文脈を捨てる */
void hajiku_session_reset(HajikuSession *s);     /* 未確定を捨てる */
void hajiku_session_set_context(HajikuSession *s, const char *before_cursor);
void hajiku_session_set_options(HajikuSession *s, int32_t direct, int32_t no_learn, int32_t fullwidth_space,
                                int32_t predict_next);
int32_t hajiku_session_input_mode(const HajikuSession *s);
void hajiku_session_set_input_mode(HajikuSession *s, int32_t mode);
int32_t hajiku_session_is_composing(const HajikuSession *s);

/* 出力 */
char *hajiku_session_take_commit(HajikuSession *s); /* 無ければ NULL */
uint32_t hajiku_session_take_forward(HajikuSession *s, uint32_t *buf, uint32_t cap);
const char *hajiku_session_preedit(HajikuSession *s, HajikuPreedit *info);
uint32_t hajiku_session_candidate_count(const HajikuSession *s);
const char *hajiku_session_candidate(HajikuSession *s, uint32_t idx);
int32_t hajiku_session_selected(const HajikuSession *s); /* -1: なし */
int32_t hajiku_session_is_predicting(const HajikuSession *s);
uint32_t hajiku_session_page_size(const HajikuSession *s);

/* ---- オンスクリーンキーボードとのつながり ----
 * OSK (hajiku-osk) がサーバ。IME はフォーカスのある入力欄のセッションに OSK の操作を適用し、状態を送り返す */
typedef struct HajikuOskLink HajikuOskLink;
HajikuOskLink *hajiku_osk_link_new(void);
void hajiku_osk_link_free(HajikuOskLink *l);
int32_t hajiku_osk_link_connect(HajikuOskLink *l); /* 受信用の fd (-1: OSK が起動していない) */
int32_t hajiku_osk_link_fd(const HajikuOskLink *l);
int32_t hajiku_osk_link_dispatch(HajikuOskLink *l, HajikuSession *s); /* 適用した数 / -1: 切れた */
void hajiku_osk_link_publish(HajikuOskLink *l, const HajikuSession *s, int32_t active);

#ifdef __cplusplus
}
#endif

#endif /* HAJIKU_H */
