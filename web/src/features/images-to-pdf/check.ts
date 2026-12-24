import { canEmbedImage } from '@/engines/pdf/client';
import { pictureProblem } from '@/platform/limits';

/**
 * A picture past the pixel limit, unless it goes into the PDF as it is:
 * only a picture that is decoded needs the memory.
 */
export async function checkPicture(file: File): Promise<string | undefined> {
  const problem = await pictureProblem(file);
  if (problem && (await canEmbedImage(await file.arrayBuffer()))) return undefined;
  return problem;
}
