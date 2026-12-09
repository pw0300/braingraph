export interface WebhookJob {
  id: string;
  targetUrl: string;
  payloadJson: string;
}

export function enqueueWebhook(job: WebhookJob): string {
  return job.id;
}

export function dispatchWithBackoff(job: WebhookJob, attempt: number): number {
  return Math.min(300, Math.pow(2, attempt) * 5);
}
