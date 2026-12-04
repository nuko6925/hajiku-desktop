// Hajiku の fcitx5 アドオン。変換・ローマ字・候補の並びはすべて Rust のコア (hajiku.h) が持ち、
// ここはキーの受け渡しと、未確定・候補一覧の表示だけを行う
#pragma once

#include <memory>
#include <string>

#include <fcitx-config/configuration.h>
#include <fcitx-utils/event.h>
#include <fcitx-config/iniparser.h>
#include <fcitx-utils/i18n.h>
#include <fcitx/action.h>
#include <fcitx/addonfactory.h>
#include <fcitx/addoninstance.h>
#include <fcitx/addonmanager.h>
#include <fcitx/inputcontextproperty.h>
#include <fcitx/inputmethodengine.h>
#include <fcitx/instance.h>

#include "hajiku.h"

namespace hajiku {

FCITX_CONFIGURATION(
    HajikuConfig,
    fcitx::Option<bool> fullwidthSpace{this, "FullwidthSpace", "空白を全角にする", false};
    fcitx::Option<bool> startDirect{this, "StartInDirect", "最初は直接入力 (半角英数) にする", true};
    fcitx::Option<bool> predictNext{this, "PredictNext", "確定のあとに次の語の候補を候補ウィンドウにも出す (オンスクリーンキーボードには常に出す)", false};
    fcitx::Option<bool> candidatesOnOsk{this, "CandidatesOnlyOnOsk", "オンスクリーンキーボードを出している間は候補を OSK にだけ出す", true};
    fcitx::Option<bool> verticalList{this, "VerticalCandidateList", "候補を縦に並べる", false};
    fcitx::Option<bool> learn{this, "Learn", "確定した語を覚えて、次から先に出す", true};
    fcitx::Option<std::string> dictDir{this, "DictDir", "辞書のディレクトリ (空なら既定)", ""};);

class HajikuIme;

/// 入力欄ごとのセッション
class HajikuState : public fcitx::InputContextProperty {
public:
    explicit HajikuState(HajikuEngine *engine) : session_(hajiku_session_new(engine)) {}
    ~HajikuState() override { hajiku_session_free(session_); }
    HajikuState(const HajikuState &) = delete;
    HajikuState &operator=(const HajikuState &) = delete;

    HajikuSession *session() const { return session_; }

private:
    HajikuSession *session_;
};

class HajikuIme final : public fcitx::InputMethodEngineV2 {
public:
    explicit HajikuIme(fcitx::Instance *instance);
    ~HajikuIme() override;

    void keyEvent(const fcitx::InputMethodEntry &entry, fcitx::KeyEvent &event) override;
    void activate(const fcitx::InputMethodEntry &entry, fcitx::InputContextEvent &event) override;
    void deactivate(const fcitx::InputMethodEntry &entry, fcitx::InputContextEvent &event) override;
    void reset(const fcitx::InputMethodEntry &entry, fcitx::InputContextEvent &event) override;

    std::string subModeLabelImpl(const fcitx::InputMethodEntry &, fcitx::InputContext &ic) override;

    const fcitx::Configuration *getConfig() const override { return &config_; }
    void setConfig(const fcitx::RawConfig &config) override;
    void reloadConfig() override;

    /// 候補をクリックした時
    void selectCandidate(fcitx::InputContext *ic, int index);

private:
    HajikuState *state(fcitx::InputContext *ic);
    void applyOptions(fcitx::InputContext *ic);
    /// コアの状態 (確定・未確定・候補) を入力欄と候補ウィンドウに反映する
    void sync(fcitx::InputContext *ic);
    void updateModeAction(fcitx::InputContext *ic);
    void toggleInputMode(fcitx::InputContext *ic);
    /// オンスクリーンキーボード (hajiku-osk) が起動していればつなぐ
    void connectOsk();
    void onOskReadable();
    /// フォーカスがあって Hajiku が使われている入力欄
    fcitx::InputContext *focusedIc();
    void publishOsk(fcitx::InputContext *ic);

    fcitx::Instance *instance_;
    HajikuConfig config_;
    HajikuEngine *engine_ = nullptr;
    fcitx::FactoryFor<HajikuState> factory_;
    fcitx::SimpleAction modeAction_;
    HajikuOskLink *osk_ = nullptr;
    std::unique_ptr<fcitx::EventSourceIO> oskIo_;
    std::unique_ptr<fcitx::EventSourceTime> oskRetry_;
    std::unique_ptr<fcitx::EventSource> oskDefer_;
};

class HajikuFactory : public fcitx::AddonFactory {
public:
    fcitx::AddonInstance *create(fcitx::AddonManager *manager) override {
        return new HajikuIme(manager->instance());
    }
};

} // namespace hajiku
