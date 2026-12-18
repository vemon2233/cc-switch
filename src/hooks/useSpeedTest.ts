import { useState, useCallback } from "react";
import { toast } from "@/lib/toast";
import { speedTestProvider } from "@/lib/api/connectivity-check";
import type { AppId } from "@/lib/api";

/**
 * 供应商真实测速：发一条 max_tokens=8 的流式小请求，
 * 测 TTFT（首 token 延迟，反映排队/思考启动）与总耗时（生成速度）。
 */
export function useSpeedTest(appId: AppId) {
  const [testingIds, setTestingIds] = useState<Set<string>>(new Set());

  const runSpeedTest = useCallback(
    async (providerId: string, providerName: string) => {
      setTestingIds((prev) => new Set(prev).add(providerId));
      try {
        const result = await speedTestProvider(appId, providerId);
        if (result.success) {
          toast.success(
            `${providerName} 测速完成: 首token ${result.ttftMs}ms / 总耗时 ${result.totalMs}ms`,
            {
              description: `模型: ${result.modelUsed}`,
              duration: 8000,
            },
          );
        } else {
          toast.error(
            `${providerName} 测速失败: ${result.error ?? "未知错误"}`,
          );
        }
        return result;
      } catch (e) {
        toast.error(`${providerName} 测速出错: ${String(e)}`);
        return null;
      } finally {
        setTestingIds((prev) => {
          const next = new Set(prev);
          next.delete(providerId);
          return next;
        });
      }
    },
    [appId],
  );

  const isSpeedTesting = useCallback(
    (providerId: string) => testingIds.has(providerId),
    [testingIds],
  );

  return { runSpeedTest, isSpeedTesting };
}
