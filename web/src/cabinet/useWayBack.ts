import { useLocation, useNavigate } from 'react-router';
import { cameFromAsk, earlierSearch } from './buyAsk';

export function useWayBack(several: boolean): () => void {
  const { pathname, search, state } = useLocation();
  const navigate = useNavigate();
  return () => {
    if (cameFromAsk(state)) {
      navigate(-1);
      return;
    }
    navigate({ pathname, search: earlierSearch(search, several) ?? '' }, { replace: true, state });
  };
}
