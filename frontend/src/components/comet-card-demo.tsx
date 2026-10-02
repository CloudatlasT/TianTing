import { useEffect, useRef, useState } from "react";
import { CometCard } from "@/components/ui/comet-card";
import { AuthFields, AuthSubmit, useAuthForm } from "./auth-fields";
import { TianTingWordmark } from "./tian-ting-wordmark";

const dayImage = "/assets/comet-day.webp";
const nightImage = "/assets/comet-night.webp";

export default function CometCardDemo({ theme, onAuthenticated }: { theme: "day" | "night"; onAuthenticated?: () => void }) {
  const day = theme === "day";
  const auth = useAuthForm();

  // 登录或注册成功（会话已建立）即通知外层切换到卡片页
  useEffect(() => {
    if (auth.authenticated) onAuthenticated?.();
  }, [auth.authenticated, onAuthenticated]);

  const [dayLoaded, setDayLoaded] = useState(false);
  const [nightLoaded, setNightLoaded] = useState(false);
  const dayImgRef = useRef<HTMLImageElement>(null);
  const nightImgRef = useRef<HTMLImageElement>(null);

  useEffect(() => {
    if (dayImgRef.current?.complete && dayImgRef.current.naturalWidth > 0) {
      setDayLoaded(true);
    }
    if (nightImgRef.current?.complete && nightImgRef.current.naturalWidth > 0) {
      setNightLoaded(true);
    }
  }, []);

  return (
    <CometCard>
      <form
        className="comet-card-content my-10 flex w-80 flex-col items-stretch rounded-[16px] border-0 p-[6px] pb-4"
        aria-label={auth.mode === "login" ? "登录天庭" : "注册天庭"}
        aria-busy={auth.busy}
        data-mode={auth.mode}
        onSubmit={auth.submit}
        onContextMenu={e => e.preventDefault()}
        noValidate
      >
        <div className="flex-1">
          <div className="auth-image-stage relative aspect-[3/4] w-full overflow-hidden rounded-[10px]">
            <img
              ref={dayImgRef}
              onLoad={() => setDayLoaded(true)}
              draggable={false}
              className="comet-card-image absolute inset-0 h-full w-full rounded-[10px] object-cover object-center pointer-events-none"
              alt=""
              src={dayImage}
              data-loaded={dayLoaded}
              style={{
                opacity: day ? (dayLoaded ? 1 : 0) : 0,
                zIndex: day ? 1 : 0,
              }}
            />
            <img
              ref={nightImgRef}
              onLoad={() => setNightLoaded(true)}
              draggable={false}
              className="comet-card-image absolute inset-0 h-full w-full rounded-[10px] object-cover object-center pointer-events-none"
              alt=""
              src={nightImage}
              data-loaded={nightLoaded}
              style={{
                opacity: !day ? (nightLoaded ? 1 : 0) : 0,
                zIndex: day ? 0 : 1,
              }}
            />
            <AuthFields auth={auth} />
          </div>
        </div>
        <div className="auth-footer">
          <h1 aria-label="TianTing"><TianTingWordmark /></h1>
          <AuthSubmit busy={auth.busy} authenticated={auth.authenticated} mode={auth.mode} />
        </div>
        {auth.feedback && <div className="auth-feedback auth-mica" data-feedback={auth.feedback.kind} role="status" aria-live="polite">{auth.feedback.text}</div>}
      </form>
    </CometCard>
  );
}
